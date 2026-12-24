# Ecosystem Workspace (`v2.0.0`)

A unified multi-platform LAN continuity suite connecting **Linux / Windows PC Hub**, **Android Phone**, and **Android TV** over zero-config mDNS (`_ecosystem._tcp.local.`), mutual-auth Ed25519 + X25519 + ChaCha20-Poly1305 AEAD WebSockets (`:8900`), and Bearer-authenticated HTTP media & guest services (`:8901`).

## Key Capabilities

- **Minimal Control Center & Cross-Device Comfort (`v2.0.0`):**
  - **CachyOS / PC Hub Tray Popover (`Super+Shift+E` on KDE, `Ctrl+Shift+E` on Windows):** Compact `392×600` frameless 3-zone Control Center (`Device Strip`, `Unified Media & Volume Card`, `Recent Clipboard`), progressive-disclosure **Network & Security** drawer, monochrome white KDE tray icon, and 3-second silent reconnect grace period (`Meta+E` is preserved for Dolphin on KDE).
  - **One-Handed Phone Home, Minimal 10-Foot TV UI & TV Mute Tile:** Thumb-friendly bottom sheet on Phone, calm redesigned TV Remote (`Back`/`Home` beneath D-pad, `More`/Keypad sheet, 3-control Now Playing with interactive seek slider), collapsible Material 3 Expressive **Ecosystem Mesh** sheet, minimal D-pad TV Home, and `TV Mute` Quick Settings Tile.
  - **Transparent Android Share Sheet (`Send to CachyOS` / `Send to Smart TV`):** Explicit `<activity-alias>` targets routed through a transparent `ShareReceiverActivity` that dispatches text/URLs immediately with an instant toast (zero UI flash) and routes files/images through encrypted `files.v2` transfer.
  - **True Handoff (Resume at Current `position_ms`):** One-tap handoff across PC, Phone, and Smart TV with automatic timestamp rewriting (YouTube / `youtu.be`, Vimeo, Twitch VOD), native TV `seekTo` fallback, and source auto-pause.
  - **First-Launch Onboarding & Cross-Network Note:** Minimal 3-step setup checklists (Phone, TV, PC Hub) that auto-hide once complete. For use outside your home Wi-Fi, connect your devices over **Tailscale** or **WireGuard**.
- **Native Linux Ecosystem Gallery (`ecosystem-gallery/`):** Lightweight Rust + Tauri v2 + Svelte 5 gallery matching Gallery 3.3 style (mounted Linux drives sidebar, Light + 12 dark themes & 17 accents, zero-blur rendering for `nouveau`, `Years/Months/Days/All Photos`, Freedesktop thumbnails, inline duplicate cleaner with Trash undo, `C` cast to TV / `Ctrl+C` clipboard IPC bridge with `pc-client`, and Google Photos OAuth 2.0 auto-uploader backed by OS keyring).
- **PC Desktop Companion Widget (`Ctrl+Shift+E`):** Floating, draggable translucent widget window (`DesktopWidget.svelte`) showing live Phone & Android TV telemetry, mirrored notifications with quick reply, pending file Accept/Reject prompts, clipboard snippets, slideable 3-device Now Playing (TV / Phone / PC), D-Pad & keyboard remote, TV Mouse launcher, Continuity Studio toggles, and compact mini-strip mode (`📌` pin + startup auto-show).
- **Slideable Now Playing (Up / Down):** Vertical drag gesture and quick position/collapse controls (`↑` / `↓`, `▾` / `▴`) across Phone TV Remote, Touchpad tab, PC Hub, and Desktop Widget to collapse Now Playing or move it between top and bottom positions.
- **Native Android TV Mouse Cursor (`/dev/uhid`):** Real kernel HID virtual mouse (`Ecosystem Virtual Mouse`) on Android TV controlled from both your Phone (`Remote` D-Pad/Mouse deck, `Touchpad` PC/TV toggle, and Android Quick Settings floating remote) and your PC's physical mouse — zero root and zero Accessibility Service.
- **Global Background `Ctrl+Shift+M` & Headless PC Hub (`pc-client`):**
  - System-wide `Ctrl+Shift+M` (TV Mouse overlay) and `Ctrl+Shift+E` (Desktop Widget) via KDE Plasma 6 `org.kde.kglobalaccel` (`ecosystem-tv-mouse.desktop` / `ecosystem-desktop-widget.desktop`, with XDG `GlobalShortcuts` portal fallback).
  - Single-instance Unix socket IPC (`~/.config/ecosystem-pc/ipc.sock`) handles `--background`, `--toggle-tv-mouse`, `--toggle-widget`, and interactive show requests cleanly with tray-only startup on login.
- **Automatic Reboot & Wi-Fi Recovery:**
  - PC Hub persists known TV TCP ADB endpoints (`~/.config/ecosystem-pc/adb_known_hosts.json`), watches `_ecosystem._tcp.local.` mDNS announcements for TV IP updates, and automatically restores `adb connect` + `:8905` `FastInputDaemon` after reboots.
  - Android Phone & TV start `EcosystemClipboardService` (`connectedDevice` foreground service) automatically on `BOOT_COMPLETED`, `USER_UNLOCKED`, and `MY_PACKAGE_REPLACED`, and immediately reconnect / re-advertise mDNS via `ConnectivityManager.NetworkCallback` once Wi-Fi comes online.
- **3-Device Background Clipboard Sync:** Loop-free bidirectional text & image clipboard sync across PC (`wl-paste`/`wl-copy` Wayland + `arboard`), Android Phone, and Android TV (via shell-privileged `:8905` `FastInputDaemon` without Accessibility Services).
- **Encrypted File Transfers, Consent Pop-Ups & LAN Casting:** Resumable chunked AEAD file transfers (`files.v2`), critical KDE/FreeDesktop **Accept / Reject** desktop notifications when PC Hub is hidden in the tray, and authenticated HTTP media casting (`:8901/media/:token`).
- **TV Remote, Keyboard, Voice Search & Bidirectional Now Playing:** Hold-repeat D-Pad keys, native `FLAG_LONG_PRESS`, UTF-8 TV keyboard bar, Closest-Mic TV Voice Search (Phone + PC mic arbiter), direct app launching, and synced Now Playing & volume controls across all 3 devices.
- **Continuity Studio, Trust Circle & Quick Access:** Continuity Camera/Mic, PipeWire `Ecosystem_Audio` sink, Sidecar display streaming, KDE Wayland `libei` RemoteDesktop (`restore_token` persisted), Notification Mirroring & Quick Reply, Find My Device, time-limited Guest Browser Remote, Dynamic Material You theming, EN / FR / AR (RTL), Home-Screen Widget, Quick Settings Tiles, and KDE KRunner / desktop actions (`ecosystem-send`).

## Repository Layout

```text
ecosystem-workspace/
├── AGENTS.md                       # Antigravity workspace rules & invariants
├── CHANGELOG.md                    # Release changelog (through v1.8.1)
├── SECURITY.md                     # Cryptographic & permission model summary
├── THREAT_MODEL.md                 # Security boundaries & threat model
├── .agents/rules/                  # Schema-first protocol contract rule
├── .antigravity/                   # Agent team delegation & phase workflows
├── proto/                          # Canonical JSON Schema (Draft 2020-12) contracts & test vectors
│   ├── events.json                 # Unified tagged-union wire message schema (47 types)
│   ├── input_events.json           # Mouse, keyboard, tap, swipe, and remote pointer schemas
│   ├── transfer.json               # Chunked transfer offer/accept/progress/done schemas
│   ├── pairing.json                # Mutual-auth Ed25519 + X25519 + PIN schemas
│   └── test-vectors/               # Shared cross-language crypto & fixture test vectors
├── pc-client/                      # Tauri v2 (Rust backend + Svelte/Vite UI)
│   ├── src-tauri/src/
│   │   ├── lib.rs                  # Tauri commands, autostart (--background), overlay window control
│   │   ├── global_shortcut.rs      # Single-instance IPC sock, KDE KGlobalAccel & XDG GlobalShortcuts
│   │   ├── tv_adb_bridge.rs        # Persistent FastInputDaemon, ADB auto-reconnect, /dev/uhid mouse, TV media
│   │   ├── network_listener.rs     # Mutual-auth WS (:8900), transfer & input router, tray consent
│   │   ├── wayland_ei.rs           # XDG RemoteDesktop + libei native Wayland driver & restore_token
│   │   ├── clipboard_watcher.rs    # Wayland wl-paste/wl-copy & arboard watcher with echo/history guard
│   │   ├── tv_voice.rs             # Closest-mic TV voice search arbiter & speech offload
│   │   ├── tray.rs                 # System tray controls (Open Hub, Control TV Mouse, Studio toggles)
│   │   └── bin/                    # ecosystem_send & ecosystem_headless_server CLIs
│   └── src/
│       ├── App.svelte              # PC Hub UI & TV Mouse / Universal Control views
│       ├── DesktopWidget.svelte    # Floating translucent desktop companion widget (Ctrl+Shift+E)
│       ├── TvMouseOverlay.svelte   # Dedicated fullscreen transparent Ctrl+Shift+M TV mouse capture overlay
│       └── main.ts                 # Routes ?mode=tv-mouse-overlay & ?mode=desktop-widget vs Hub UI
├── mobile-tv-client/               # Unified Flutter + Kotlin app (Android Phone & Android TV)
│   ├── android/app/src/main/
│   │   ├── AndroidManifest.xml     # Phone + Leanback + QS Tiles + Widget + BootReceiver
│   │   └── kotlin/com/ecosystem/client/
│   │       ├── EcosystemClipboardService.kt  # connectedDevice FGS, mesh client, NetworkCallback, clipboard
│   │       ├── LocalPeerServer.kt            # Android TV hardened :8900 WS + :8901 HTTP + mDNS server
│   │       ├── FastInputClient.kt            # Loopback :8905 FastInputDaemon client
│   │       ├── FloatingRemoteActivity.kt     # Quick Settings mini-remote with D-Pad & Mouse touchpad
│   │       ├── BootReceiver.kt               # BOOT_COMPLETED / USER_UNLOCKED / MY_PACKAGE_REPLACED starter
│   │       └── QuickActionHelpers.kt         # Wire JSON formatters & launch action sanitizer
│   └── lib/                        # Flutter UI & protocol core (mobile/, tv/, core/)
└── tools/
    ├── fast-input/                 # FastInputDaemon.java + reproducible fast_input.dex & SHA-256
    ├── linux/                      # Desktop / helper integration scripts
    ├── proto_gen.py                # Cross-language protocol parity verifier (Rust/Dart/TS vs proto/)
    └── test-harness/               # Schema validator, mock server, latency benchmark & E2E tests
```

## Verification Suite

```bash
# 1. Verify Dalvik DEX build & SHA-256 integrity
./tools/fast-input/build_dex.sh --check

# 2. Verify Rust, Dart, and TypeScript types match /proto/*.json
python3 tools/proto_gen.py --check

# 3. Validate all /proto JSON schemas and sample wire messages
python3 tools/test-harness/schema_validator.py

# 4. Run encrypted E2E protocol & latency integration tests
python3 tools/test-harness/test_e2e.py

# 5. Run Rust unit & integration tests
cd pc-client/src-tauri && cargo test

# 6. Run Android JVM unit tests & Kotlin compilation
cd mobile-tv-client/android && ./gradlew :app:testDebugUnitTest :app:compileDebugKotlin

# 7. Run Flutter unit & widget tests
cd mobile-tv-client && flutter test
```

## Building & Running Native Targets

### PC Client (`pc-client/`)

Prerequisites:
- Rust & Cargo, Node.js & npm
- Linux packages (Arch): `sudo pacman -S --needed base-devel webkit2gtk-4.1 libappindicator-gtk3 libxkbcommon libei wl-clipboard nodejs npm`
- Linux packages (Ubuntu/Debian): `sudo apt-get install -y build-essential pkg-config libglib2.0-dev libgtk-3-dev libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxkbcommon-dev wl-clipboard`

Development & release builds:
```bash
cd pc-client
npm install

# Run in dev mode
npm run tauri dev

# Build release binary with bundled frontend assets (`custom-protocol`)
npx tauri build --no-bundle

# Build companion CLI binaries
cd src-tauri
cargo build --release --features tauri/custom-protocol --bin ecosystem_headless_server --bin ecosystem_send
```

Runtime flags (`ecosystem-pc`):
- `--background`: start silently in the system tray (used for desktop autostart; shows Desktop Widget if enabled)
- `--toggle-tv-mouse`: toggle the fullscreen transparent Android TV mouse overlay via single-instance IPC (bound globally on KDE Plasma 6 to `Ctrl+Shift+M`)
- `--toggle-widget`: toggle the floating Desktop Companion Widget via single-instance IPC (bound globally on KDE Plasma 6 to `Ctrl+Shift+E`)

### Mobile & Android TV Client (`mobile-tv-client/`)

Prerequisites:
- Flutter SDK (`3.22+` / Dart `3.4+`) & Android SDK

```bash
cd mobile-tv-client
flutter pub get

# Debug run on attached Phone or Android TV
flutter run

# Build signed release split APKs (configure local ANDROID_KEYSTORE_* env vars first)
flutter build apk --release --split-per-abi
```
