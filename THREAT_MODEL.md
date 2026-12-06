# Ecosystem Threat Model (v1.1.0)

## 1. Assets

1. **Desktop input injection** (Wayland `libei` / X11 / Win32 pointer & keyboard control).
2. **Live desktop display** (Sidecar PipeWire XDG ScreenCast stream `screen_out`).
3. **Camera & Microphone streams** (Continuity Camera `/dev/video10`, Continuity Mic `Ecosystem_Mic`, one-shot Photo/Document Capture).
4. **Clipboard contents** (passwords, OTPs, private URLs, and PNG/JPEG images synced across devices).
5. **Transferred & browsed files** (`files.v2` transfers + allowlisted Wireless Phone Storage Browser).
6. **Phone notifications & device controls** (2FA codes, inline Quick Reply, Flashlight/DND/Volume quick actions, Find My Device alarm).
7. **Android Accessibility gesture injection** (Pure Wi-Fi Universal Control `EcosystemAccessibilityService`).
8. **Long-term Ed25519 identity keys** (PC KWallet / FreeDesktop Secret Service with `0600` file fallback; Android Keystore-wrapped seed).

## 2. Adversary Models & Mitigations

| Adversary | Capabilities | Primary Mitigations |
| --- | --- | --- |
| **Passive LAN sniffer** | Reads all Wi-Fi / LAN traffic | Ephemeral X25519 ECDH + HKDF-SHA256 directional keys + ChaCha20-Poly1305 AEAD on control, bulk `files.v2`, audio, mic, camera, sidecar, and `cast_out` WebSockets (`:8900`). Legacy plaintext HTTP file routes removed. |
| **Active LAN MITM** | Intercepts, modifies, replays, or injects packets | Mutual Ed25519 authentication over `server_handshake_transcript` + `channel_binding` covering both nonces, both X25519 keys, and SHA-256 of canonical `(proto, caps)` to prevent capability stripping / downgrade. Monotonic AEAD counters + Poly1305 tags reject replays and reordering. QR pairing pins the 16-hex SHA-256 fingerprint out of band. |
| **Malicious web page** | Cross-site WebSocket / HTTP requests from a browser tab | WebSocket `:8900` and fallback cast HTTP `:8901` reject any request carrying an `Origin` header (`403 Forbidden`), with no wildcard CORS. |
| **Lost or stolen paired phone** | Physical access to a previously paired device | **Permission Model v2:** sensitive capabilities (`screen`, `camera`, `mic`, `audio`, `storage`, `quick_actions`) default to **`false` (deny)** and new-pair file transfers default to **`ask`**. Unsolicited `stream_open` or continuity commands without either explicit per-device permission or an active PC-initiated session return `E_FORBIDDEN`. Instant peer revocation drops active sockets and revokes cast tokens. |
| **Unwanted screen capture** | Screen share triggered without user consent | XDG Desktop Portal ScreenCast refusal (`ResponseError::Cancelled`) aborts capture immediately (`backend = "declined"`) and **never** falls back to `spectacle`. Fallback occurs only when the portal service itself is unavailable. |
| **Accessibility service abuse** | Abuse of Android `AccessibilityService` (`canRetrieveWindowContent="true"`) | Strictly on-demand gesture injection and focused-field text input; zero passive event scraping, never logs or transmits window content; 15-minute idle auto-timeout; persistent "Universal Control Active — Tap to Stop" notification; auto-disabled immediately on WebSocket disconnect. Distributed via GitHub Releases / F-Droid (not Play Store). |
| **Path traversal / oversized payloads** | Sends `../` paths or oversized frames | 1 MiB WebSocket frame limit, 5s pre-auth deadline, 16-socket unauthenticated cap, per-IP + per-device PIN rate limiting, filename sanitization + `create_new(true)` collision avoidance, SHA-256 finalization check, and strict 4-root allowlist (`DCIM/Camera`, `Pictures/Screenshots`, `Download`, `Documents`) with canonical-path checks in `PhoneStorageHelper.kt`. |

## 3. Known Residual Risks & Next Milestones

1. **Pairwise Trust vs. Trust Circle:** Trust is currently pairwise per device; revoking a lost phone on PC does not yet propagate automatically to Android TV. A **Trust Circle** with a root-signed device certificate chain and gossip revocation is planned next.
2. **Signed Update Verification:** The GitHub Releases update checker currently compares version metadata over HTTPS (`api.github.com`); cryptographic release-manifest signature verification and AppImage/Flatpak packaging are planned next.
3. **Non-QR Pairing (Manual IP / Beacon):** Without scanning the QR code, the initial server key is not pinned out of band; mitigated by 6-digit Short Authentication Code (SAC) comparison + interactive PC approval.
4. **Local Malware / Compromised OS:** Malware running with the user's UID on Linux or root on Android can access the active session or desktop input directly.
