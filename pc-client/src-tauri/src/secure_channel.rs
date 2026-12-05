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
/// to prove server identity, bind the server's ephemeral X25519 key, and (in v1.1+)
/// bind the SHA-256 of canonical `(proto, caps)` so an active MITM cannot strip capabilities.
pub fn server_handshake_transcript(
    server_device_id: &str,
    server_nonce: &[u8; 32],
    server_ephemeral_pub: &[u8; 32],
    server_hello_hash: Option<&[u8; 32]>,
) -> Vec<u8> {
    let extra = if server_hello_hash.is_some() { 32 } else { 0 };
    let mut buf = Vec::with_capacity(17 + server_device_id.len() + 1 + 32 + 32 + extra);
    buf.extend_from_slice(b"ecosystem-v2-srv|");
    buf.extend_from_slice(server_device_id.as_bytes());
    buf.push(b'|');
    buf.extend_from_slice(server_nonce);
    buf.extend_from_slice(server_ephemeral_pub);
    if let Some(h) = server_hello_hash {
        buf.extend_from_slice(h);
    }
    buf
}

/// Computes the 32-byte SHA-256 channel binding hash that clients sign with Ed25519.
/// In v1.1+, binds both sides' canonical `(proto, caps)` hashes to prevent downgrade attacks.
pub fn compute_channel_binding(
    server_device_id: &str,
    server_ed25519_pub: &[u8; 32],
    server_nonce: &[u8; 32],
    client_nonce: &[u8; 32],
    server_x25519_pub: &[u8; 32],
    client_x25519_pub: &[u8; 32],
    server_hello_hash: Option<&[u8; 32]>,
    client_hello_hash: Option<&[u8; 32]>,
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
    if let (Some(sh), Some(ch)) = (server_hello_hash, client_hello_hash) {
        hasher.update(sh);
        hasher.update(ch);
    }
    hasher.finalize().into()
}

/// Derives a 6-digit Short Authentication Code (SAC) from the handshake `channel_binding`
/// for visual out-of-band comparison during non-QR (manual/beacon) pairing.
pub fn short_auth_code(channel_binding: &[u8; 32]) -> String {
    let val = u32::from_be_bytes([
        channel_binding[0],
        channel_binding[1],
        channel_binding[2],
        channel_binding[3],
    ]) % 1_000_000;
    format!("{:06}", val)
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

    pub fn from_secret_bytes(bytes: [u8; 32]) -> Self {
        let secret = StaticSecret::from(bytes);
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
    #[allow(clippy::too_many_arguments)]
    pub fn derive_channel(
        self,
        is_server: bool,
        server_device_id: &str,
        server_ed25519_pub: &[u8; 32],
        server_nonce: &[u8; 32],
        client_nonce: &[u8; 32],
        peer_ephemeral_pub: &[u8; 32],
        server_hello_hash: Option<&[u8; 32]>,
        client_hello_hash: Option<&[u8; 32]>,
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
            server_hello_hash,
            client_hello_hash,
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

    pub fn auth_code(&self) -> String {
        short_auth_code(&self.channel_binding)
    }

    /// Raw binary AEAD seal for zero-overhead encrypted bulk transfer chunks.
    pub fn seal_bytes(&mut self, plaintext: &[u8]) -> Result<(u64, Vec<u8>), String> {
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
                    msg: plaintext,
                    aad: &aad,
                },
            )
            .map_err(|_| "AEAD encryption failed".to_string())?;
        Ok((counter, ct))
    }

    /// Raw binary AEAD open enforcing strict monotonic counters and Poly1305 tag verification.
    pub fn open_bytes(&mut self, counter: u64, ciphertext: &[u8]) -> Result<Vec<u8>, String> {
        if counter != self.recv_counter {
            return Err(format!(
                "AEAD counter mismatch (expected {}, got {})",
                self.recv_counter, counter
            ));
        }
        if ciphertext.len() < 16 {
            return Err("AEAD ciphertext too short".to_string());
        }
        let nonce = build_aead_nonce(counter);
        let aad = build_aead_aad(counter);
        let pt = self
            .recv_cipher
            .decrypt(
                &nonce,
                Payload {
                    msg: ciphertext,
                    aad: &aad,
                },
            )
            .map_err(|_| "AEAD authentication tag verification failed".to_string())?;
        self.recv_counter = self
            .recv_counter
            .checked_add(1)
            .ok_or_else(|| "AEAD recv counter overflow".to_string())?;
        Ok(pt)
    }

    pub fn encrypt_text(&mut self, plaintext: &str) -> Result<(u64, String), String> {
        let (counter, ct) = self.seal_bytes(plaintext.as_bytes())?;
        Ok((counter, BASE64.encode(ct)))
    }

    pub fn decrypt_text(&mut self, counter: u64, ciphertext_b64: &str) -> Result<String, String> {
        let ct = BASE64
            .decode(ciphertext_b64)
            .map_err(|_| "Invalid base64 ciphertext".to_string())?;
        let pt = self.open_bytes(counter, &ct)?;
        String::from_utf8(pt).map_err(|_| "Decrypted frame is not valid UTF-8".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pairing::verify_ed25519_signature;
    use crate::protocol::{canonical_hello_json, hello_caps_hash, ProtocolVersion};

    fn decode_hex32(s: &str) -> [u8; 32] {
        let v = hex::decode(s).unwrap();
        v.try_into().unwrap()
    }

    #[test]
    fn x25519_hkdf_chacha20poly1305_roundtrip_and_replay_protection() {
        let srv_eph = EphemeralKeypair::generate();
        let cli_eph = EphemeralKeypair::generate();
        let srv_pub = srv_eph.public_bytes();
        let cli_pub = cli_eph.public_bytes();
        let srv_ed_pub = [7u8; 32];
        let srv_nonce = [1u8; 32];
        let cli_nonce = [2u8; 32];
        let sh = hello_caps_hash(ProtocolVersion::CURRENT, &["input".into()]);
        let ch = hello_caps_hash(ProtocolVersion::CURRENT, &["input".into()]);

        let mut server_ch = srv_eph
            .derive_channel(
                true,
                "pc-1",
                &srv_ed_pub,
                &srv_nonce,
                &cli_nonce,
                &cli_pub,
                Some(&sh),
                Some(&ch),
            )
            .unwrap();
        let mut client_ch = cli_eph
            .derive_channel(
                false,
                "pc-1",
                &srv_ed_pub,
                &srv_nonce,
                &cli_nonce,
                &srv_pub,
                Some(&sh),
                Some(&ch),
            )
            .unwrap();

        assert_eq!(server_ch.channel_binding(), client_ch.channel_binding());
        assert_eq!(server_ch.auth_code(), client_ch.auth_code());

        let (c0, ct0) = client_ch.encrypt_text("secret pin 123456").unwrap();
        assert_eq!(c0, 0);
        assert_eq!(
            server_ch.decrypt_text(c0, &ct0).unwrap(),
            "secret pin 123456"
        );

        // Replay of counter 0 MUST fail
        assert!(server_ch.decrypt_text(c0, &ct0).is_err());

        // Raw binary seal_bytes / open_bytes roundtrip
        let (s0, sraw0) = server_ch.seal_bytes(&[0xDE, 0xAD, 0xBE, 0xEF]).unwrap();
        assert_eq!(s0, 0);
        assert_eq!(client_ch.open_bytes(s0, &sraw0).unwrap(), &[0xDE, 0xAD, 0xBE, 0xEF]);

        // Tampered ciphertext MUST fail authentication tag check
        let (c1, ct1) = client_ch.encrypt_text("clipboard secret").unwrap();
        let mut raw = BASE64.decode(&ct1).unwrap();
        raw[0] ^= 0xFF;
        assert!(server_ch.decrypt_text(c1, &BASE64.encode(raw)).is_err());
    }

    #[test]
    fn reproduces_shared_known_answer_vectors_byte_for_byte() {
        let vec_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../proto/test-vectors/secure_channel.json");
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&vec_path).expect("read vectors"))
                .expect("parse vectors");

        let server_id = v["server_device_id"].as_str().unwrap();
        let srv_ed_pub = decode_hex32(v["server_ed25519_pub_hex"].as_str().unwrap());
        let srv_ed_b64 = v["server_ed25519_pub_b64"].as_str().unwrap();
        let srv_x_priv = decode_hex32(v["server_x25519_priv_hex"].as_str().unwrap());
        let cli_x_priv = decode_hex32(v["client_x25519_priv_hex"].as_str().unwrap());
        let srv_nonce = decode_hex32(v["server_nonce_hex"].as_str().unwrap());
        let cli_nonce = decode_hex32(v["client_nonce_hex"].as_str().unwrap());

        let srv_caps: Vec<String> = v["server_caps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap().to_string())
            .collect();
        let cli_caps: Vec<String> = v["client_caps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap().to_string())
            .collect();

        assert_eq!(
            canonical_hello_json(ProtocolVersion::CURRENT, &srv_caps),
            v["server_hello_canonical"].as_str().unwrap()
        );
        assert_eq!(
            canonical_hello_json(ProtocolVersion::CURRENT, &cli_caps),
            v["client_hello_canonical"].as_str().unwrap()
        );

        let sh = hello_caps_hash(ProtocolVersion::CURRENT, &srv_caps);
        let ch = hello_caps_hash(ProtocolVersion::CURRENT, &cli_caps);
        assert_eq!(hex::encode(sh), v["server_hello_hash_hex"].as_str().unwrap());
        assert_eq!(hex::encode(ch), v["client_hello_hash_hex"].as_str().unwrap());

        let srv_eph = EphemeralKeypair::from_secret_bytes(srv_x_priv);
        let cli_eph = EphemeralKeypair::from_secret_bytes(cli_x_priv);
        assert_eq!(
            hex::encode(srv_eph.public_bytes()),
            v["server_x25519_pub_hex"].as_str().unwrap()
        );
        assert_eq!(
            hex::encode(cli_eph.public_bytes()),
            v["client_x25519_pub_hex"].as_str().unwrap()
        );

        let transcript =
            server_handshake_transcript(server_id, &srv_nonce, &srv_eph.public_bytes(), Some(&sh));
        assert_eq!(
            hex::encode(&transcript),
            v["server_transcript_v11_hex"].as_str().unwrap()
        );
        verify_ed25519_signature(
            srv_ed_b64,
            &transcript,
            v["server_signature_v11_b64"].as_str().unwrap(),
        )
        .expect("server Ed25519 signature must match vector");

        let srv_pub = srv_eph.public_bytes();
        let cli_pub = cli_eph.public_bytes();

        let binding_v10 = compute_channel_binding(
            server_id, &srv_ed_pub, &srv_nonce, &cli_nonce, &srv_pub, &cli_pub, None, None,
        );
        assert_eq!(hex::encode(binding_v10), v["channel_binding_v10_hex"].as_str().unwrap());
        assert_eq!(short_auth_code(&binding_v10), v["short_auth_code_v10"].as_str().unwrap());

        let mut srv_ch = srv_eph
            .derive_channel(
                true, server_id, &srv_ed_pub, &srv_nonce, &cli_nonce, &cli_pub, Some(&sh), Some(&ch),
            )
            .unwrap();
        let mut cli_ch = cli_eph
            .derive_channel(
                false, server_id, &srv_ed_pub, &srv_nonce, &cli_nonce, &srv_pub, Some(&sh), Some(&ch),
            )
            .unwrap();

        assert_eq!(
            hex::encode(cli_ch.channel_binding()),
            v["channel_binding_v11_hex"].as_str().unwrap()
        );
        assert_eq!(cli_ch.auth_code(), v["short_auth_code_v11"].as_str().unwrap());

        for frame in v["c2s_frames"].as_array().unwrap() {
            let expected_c = frame["counter"].as_u64().unwrap();
            let pt = frame["plaintext_utf8"].as_str().unwrap();
            let (c, ct_b64) = cli_ch.encrypt_text(pt).unwrap();
            assert_eq!(c, expected_c);
            assert_eq!(ct_b64, frame["ciphertext_b64"].as_str().unwrap());
            assert_eq!(srv_ch.decrypt_text(c, &ct_b64).unwrap(), pt);
        }

        let s0 = &v["s2c_frames"][0];
        let (sc0, sct0) = srv_ch.encrypt_text(s0["plaintext_utf8"].as_str().unwrap()).unwrap();
        assert_eq!(sc0, 0);
        assert_eq!(sct0, s0["ciphertext_b64"].as_str().unwrap());
        assert_eq!(cli_ch.decrypt_text(sc0, &sct0).unwrap(), s0["plaintext_utf8"].as_str().unwrap());

        let s1 = &v["s2c_frames"][1];
        let raw_pt = hex::decode(s1["plaintext_hex"].as_str().unwrap()).unwrap();
        let (sc1, sct1_raw) = srv_ch.seal_bytes(&raw_pt).unwrap();
        assert_eq!(sc1, 1);
        assert_eq!(hex::encode(&sct1_raw), s1["ciphertext_hex"].as_str().unwrap());
        assert_eq!(cli_ch.open_bytes(sc1, &sct1_raw).unwrap(), raw_pt);
    }

    #[test]
    fn fuzz_random_bytes_and_mutated_frames_never_panic() {
        let srv_eph = EphemeralKeypair::generate();
        let cli_eph = EphemeralKeypair::generate();
        let srv_pub = srv_eph.public_bytes();
        let cli_pub = cli_eph.public_bytes();
        let mut srv_ch = srv_eph
            .derive_channel(true, "pc", &[0u8; 32], &[1u8; 32], &[2u8; 32], &cli_pub, None, None)
            .unwrap();
        let mut cli_ch = cli_eph
            .derive_channel(false, "pc", &[0u8; 32], &[1u8; 32], &[2u8; 32], &srv_pub, None, None)
            .unwrap();

        // Deterministic xorshift64* PRNG for reproducible CI fuzzing.
        let mut seed: u64 = 0x5EED_CAFE_BEEF_1234;
        let mut next_u64 = || -> u64 {
            seed ^= seed >> 12;
            seed ^= seed << 25;
            seed ^= seed >> 27;
            seed.wrapping_mul(0x2545_F491_4F6C_DD1D)
        };

        for iter in 0..500u64 {
            let len = (next_u64() as usize) % 2048;
            let mut buf = vec![0u8; len];
            for b in &mut buf {
                *b = (next_u64() & 0xFF) as u8;
            }
            assert!(srv_ch.open_bytes(iter, &buf).is_err());

            // Also test malformed base64 & random bytes through decrypt_text
            let b64 = BASE64.encode(&buf);
            assert!(srv_ch.decrypt_text(iter, &b64).is_err());
            assert!(srv_ch.decrypt_text(iter, "!!!not-valid-base64!!!").is_err());
        }

        // Verify valid roundtrip still succeeds after 500 failed attempts (counters untouched)
        let (c0, ct0) = cli_ch.seal_bytes(b"post-fuzz-check").unwrap();
        assert_eq!(c0, 0);
        // Flipping any single byte in valid ciphertext must fail and never advance counter
        let mut corrupted = ct0.clone();
        corrupted[ct0.len() / 2] ^= 0x01;
        assert!(srv_ch.open_bytes(c0, &corrupted).is_err());
        assert_eq!(srv_ch.open_bytes(c0, &ct0).unwrap(), b"post-fuzz-check");
    }
}
