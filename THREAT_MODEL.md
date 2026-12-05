# Ecosystem Threat Model (v0.5.0)

## 1. Assets

1. **Desktop input injection** (Wayland `libei` / X11 / Win32 pointer & keyboard control).
2. **Clipboard contents** (passwords, OTPs, private URLs synced across devices).
3. **Transferred files** (photos, documents, archives sent between PC, Phone, and TV).
4. **Phone notifications** (2FA codes, private messages, banking alerts).
5. **Long-term Ed25519 identity keys** (PC `~/.config/ecosystem-pc/identity.json`, Android Keystore-wrapped seed).

## 2. Adversary Models

| Adversary | Capabilities | Primary Mitigations |
| --- | --- | --- |
| **Passive LAN sniffer** | Reads all Wi-Fi / LAN traffic | Ephemeral X25519 ECDH + HKDF-SHA256 directional keys + ChaCha20-Poly1305 AEAD on both control and bulk transfer WebSockets (`:8900`). Legacy plaintext HTTP file routes (`/upload`, `/files`, `/downloads/:name`) removed. |
| **Active LAN MITM** | Intercepts, modifies, replays, or injects packets | Mutual Ed25519 authentication over `server_handshake_transcript` + `channel_binding` covering both nonces, both X25519 keys, and SHA-256 of canonical `(proto, caps)` to prevent capability stripping / downgrade. Monotonic AEAD counters + Poly1305 tags reject replays and reordering. QR pairing pins the 16-hex SHA-256 fingerprint out of band. |
| **Malicious web page** | Cross-site WebSocket / HTTP requests from a browser tab | WebSocket `:8900` and cast HTTP `:8901` reject any request carrying an `Origin` header (`403 Forbidden`), with no wildcard CORS. |
| **Lost or stolen phone** | Physical access to a previously paired device | Instant peer revocation from PC Hub deletes trust immediately, drops active sockets, and revokes cast tokens. Per-device permissions (`input`, `clipboard`, `files: deny/ask/allow`, `notifications`) enforce least privilege. |
| **Malicious paired device** | Sends malformed, oversized, or path-traversal payloads | Explicit 1 MiB WebSocket frame limit, pre-auth 5s deadline & 16-connection cap, per-IP + per-device PIN rate limiting, filename sanitization (`../` stripped), `create_new(true)` no-overwrite (`name (1)`), max size cap (4 GiB default), and SHA-256 finalization check. |

## 3. Known Residual Risks

1. **Plaintext LAN Media Casting (`:8901/media/:token`):** `libmpv` on Android TV cannot pin self-signed certificates without a local loopback decrypting proxy. Mitigated in v0.5.0 by binding each cast token to the target device's source IP and revoking tokens immediately when casting stops or the control WebSocket closes. Encrypted casting via a TV loopback proxy is scheduled for v0.6.0.
2. **Non-QR Pairing (Manual IP / Beacon):** Without scanning the QR code, the initial server key is not pinned out of band. Mitigated by displaying a 6-digit Short Authentication Code (SAC) derived from `channel_binding` for visual comparison on both screens alongside interactive PC approval.
3. **Local Malware / Compromised OS:** If malware runs with the user's UID on the PC or root on Android, it can read `~/.config/ecosystem-pc/identity.json` (0600 permissions) or observe OS input directly. Desktop keyring storage with file fallback is planned for v0.6.0.
