# Changelog

All notable changes to Ecosystem are documented in this file.

## [2.0.0] - 2026-12-24

### Minimal UI Redesign, Official Branding, Share Sheet, True Handoff & Resilience
- **Official v2.0.0 Brand Icons & Monochrome Tray Mark:**
  - Generated Tauri desktop icons (`32x32.png`, `128x128.png`, `128x128@2x.png`, `icon.png`, `icon.ico`, `icon.icns`), pure-white monochrome KDE tray icon (`tray-monochrome.png`), Android launcher mipmaps (`mdpi`–`xxxhdpi`), Material 3 adaptive icon with monochrome themed layer (`ic_launcher_foreground.png`, `ic_launcher_monochrome.png`, `#0B0D10` `ic_launcher_background.xml`), Android TV banner (`320×180` `drawable-xhdpi/tv_banner.png`), and matching in-app header brand marks.
- **Minimal 3-Zone UI Across All Three Surfaces (`pc-client`, `mobile-tv-client`):**
  - **PC Hub (`pc-client`):** Compact `392×600` tray popover (`Super+Shift+E` on KDE so Dolphin keeps `Meta+E`; `Ctrl+Shift+E` on Windows) with Device Strip, Unified Media Card (interactive seek bar), 3-item Recent Clipboard Quick Drop, and slide-over Network & Security drawer.
  - **Android Phone:** One-handed bottom sheet Home, calm redesigned TV Remote (`Back`/`Home` beneath D-pad, `More`/Keypad sheet, 3-control Now Playing with interactive seek slider + overflow `Stop`), collapsible Material 3 Expressive `EcosystemMeshSheet` with deduplicated peer list and horizontal color swatches, and `TV Mute` Quick Settings Tile.
  - **Android Smart TV:** Minimal 10-foot UI with 4 D-pad focusable buttons (`Duration.zero` focus switch), wide volume bar, and unpaired/incomplete setup checklist overlay.
- **First-Launch 3-Step Onboarding Checklists:** Auto-hiding checklists on Phone, TV, and PC Hub (accessible later from Mesh / Network drawer), including a subtle **Tailscale / WireGuard** cross-network tip.
- **Transparent Android Share Sheet (`Send to CachyOS` / `Send to Smart TV`):** Explicit `<activity-alias>` targets via `ShareReceiverActivity` dispatching text/URLs immediately with an instant toast and zero UI flash; images/files route through encrypted `files.v2` transfer.
- **True Handoff (Resume at Current `position_ms`):** Added `url` on `media_state` and `position_ms`/`target` on `handoff_activity`, timestamp rewriting across Rust/Kotlin/Dart (`youtube.com`, `youtu.be`, `vimeo.com`, `twitch.tv/videos/`), delayed native TV `seekTo` fallback, source auto-pause, and minimal Handoff chips that hide when no resumable URL exists.
- **Connection Resilience & Smart Auto-Target:** Added 3-second silent reconnect grace period (`ConnectionGraceTracker` / `ConnectionGraceController`) and smart initial target selection prioritizing actively playing TV, then PC.

## [1.9.0] - 2026-12-24

### Desk Companion, Ecosystem Gallery & Cross-Device Reliability Fixes
- **WinDock-Style Desk Companion (`pc-client`, `mobile-tv-client`, `proto/`):**
  - Reuses Ecosystem's existing mDNS discovery and mutual-auth `Ed25519` + `X25519` + `ChaCha20-Poly1305` channel (`:8900`) — zero Node.js server, WebView, UDP broadcast, or PIN server.
  - Added modular Rust `input_engine.rs` (240 Hz rate limit with `MouseMove` coalescing, 500 ms heartbeat, 2 s idle auto-release, and French AZERTY-safe UTF-8 clipboard paste injection with snapshot restore).
  - Added `desk_companion.rs` with `.desktop` app enumeration/launch (strict PNG-only resized icons ≤ 48×48, ≤ 12 KiB/icon, ≤ 384 KiB response cap), `spectacle` screenshot/recording with `SIGINT` graceful stop on disconnect/exit, KDE power actions (`qdbus6` / `loginctl` / `systemctl`), and PNG/SVG signature injection.
  - Added native Flutter `DeskCompanionScreen` (Material 3 Expressive, reorderable app dock grid, quick controls drawer, touchpad, keyboard, and signature pad).
- **Native Linux Ecosystem Gallery (`ecosystem-gallery/`, Rust + Tauri v2 + Svelte 5):**
  - Gallery 3.3 style UI with left sidebar (`Library`, `Favorites`, `Recents`, `Screenshots`, `Animated`, `Folders`, mounted Linux `Drives` with live free space, `Duplicates`, `Settings`), top pill header (`< >`, `Years | Months | Days | All Photos`, `Grid | List | Folders`, `− / +` zoom, search), Light + 12 dark themes, 17 accent colors, and zero `backdrop-filter`/blur for `nouveau` + Mesa.
  - Parallel `walkdir` + `rayon` scanning (`JPG/PNG/GIF/WEBP/BMP/SVG`), Freedesktop thumbnail cache (`~/.cache/thumbnails/{normal,large}` via `thumb://`), safe Trash deletion + Undo, SQLite WAL index, two-stage exact duplicate cleaner (`size → 64 KB xxh3 → full xxh3`) + optional perceptual `dHash64`, and inline `Keep` / `Remove` cleanup UI.
  - Unix Domain Socket IPC bridge (`/run/user/$UID/ecosystem-gallery.sock`, `0600`) with `pc-client` for `C` cast to Android TV, `Ctrl+C` clipboard sync, and live theme sync, plus Google Photos OAuth 2.0 loopback PKCE auto-uploader (`photoslibrary.appendonly`) with KWallet/Secret Service keyring storage.
- **Cross-Device Sync & PC Hub Fixes:**
  - Notifications: `sessionConnectedAtMs` connect cutoff, `activeNotifications` seeding, `FLAG_GROUP_SUMMARY` filter, per-key throttling, and bounded 200-entry dedupe caches on both Android and PC Hub.
  - Pairing/Discovery: filtered virtual/loopback/link-local/IPv6 adapters in `discovery.rs` (`local_ip_address::list_afinet_netifas()` + `.enable_addr_auto()`), added Windows Firewall/Public-profile `doctor.rs` check with PowerShell fix command, and added actionable key-changed toast + immediate background reconnect after pairing.
  - PC → Phone File Transfer: switched `send_file_to_device` to encrypted `:8900` `files.v2` `download` offers with real SHA-256 verification, Android `MediaStore.Downloads` save bridge, throttled `TransferProgress` updates, `TransferState::Completed`/`Failed`, and `Clear finished` UI.
  - Clipboard & File Picker: CRLF/LF normalized hashing + `OpenClipboard` retry + `spawn_blocking` reads in `clipboard_watcher.rs`, foreground hash echo suppression in `MainActivity.kt`, direct Dart `clipboard_sync` handling, and `tauri-plugin-dialog` (`rfd`) with `kdialog` / `zenity` / `ashpd` (3 s timeout) fallbacks.

## [1.8.1] - 2026-12-08

### End-to-End Phone Remote Control & WebSocket Reliability Audit Fixes
- **TV `LocalPeerServer.kt` Frame & FastInput Stability:** Guarded WebSocket Ping->Pong (`0x9` -> `0xA`) and handshake frames with `activeClient.writeLock`, split loopback `FastInputDaemon` (`:8905`) into separate fire-and-forget vs request/reply sockets (eliminating `mouse_hide` reply desync), moved TV `key_action` / `media_control` onto a dedicated `inputExecutor` (eliminating 3.5s `dumpsys` stalls on the WebSocket reader thread), and mapped `Delete` (`67`) and `ForwardDelete` (`112`).
- **Phone Remote UI, Background Fallback & Resume Recovery (`ws_client.dart`, `mobile_home.dart`, `remote_screen.dart`, `touchpad_screen.dart`, `MainActivity.kt`):** Fixed `AppLifecycleState.resumed` stale-socket blackholes via `forceReconnect()`, preferred direct `_tvWs` for TV media controls, added instant fallback from Flutter WebSocket to the persistent `EcosystemClipboardService` background link (plus a compact offline banner with one-tap reconnect when offline), fixed TV Keyboard Bar Backspace (`Backspace`) and explicit `target` (`tv`/`pc`) routing across D-Pad, keyboard, and quick-launch apps, and avoided killing healthy background sockets during `savePeerConfig`.
- **Phone Control from PC Hub & Desktop Widget (`tv_adb_bridge.rs`, `lib.rs`, `network_listener.rs`, `EcosystemClipboardService.kt`, `FastInputClient.kt`, `EcosystemNotificationListener.kt`, `FastInputDaemon.java`):**
  - Added automatic `adb mdns services` Phone wireless ADB reconnection (`_adb-tls-connect._tcp` priority + separate `adb_known_phone_hosts.json`) so PC <-> Phone ADB recovers automatically after reboots and DHCP leases.
  - Enabled Phone background WebSocket remote control (`remote_pointer`, `key_action`, `text_input`, `mouse_*`, `launch_app`, `expand_notifications`) over shell-privileged `:8905` `FastInputDaemon` (dynamic `--token-file` reload on auth, BAL-free app launching, UTF-8 text injection) with **zero Accessibility Service** and eliminated ADB+WS double-firing in `lib.rs` / `network_listener.rs`.
  - Upgraded Phone media controls to drive active external `MediaController.transportControls` directly via `EcosystemNotificationListener` before `AudioManager` fallback, and surfaced offline errors cleanly in PC Hub & Desktop Widget UI.

## [1.8.0] - 2026-12-08

### Slideable Up/Down Now Playing & Floating PC Desktop Companion Widget
- **Slideable Up/Down Now Playing (`remote_screen.dart`, `mobile_home.dart`, `App.svelte`, `DesktopWidget.svelte`):** Added vertical slide/drag gestures and quick position/collapse controls (`↑ / ↓`, `▾ / ▴`) to Now Playing across Phone TV Remote, Touchpad tab (showing PC or TV playback), PC Hub, and the new Desktop Widget so you can collapse Now Playing or slide it between top and bottom positions smoothly.
- **PC Desktop Companion Widget (`DesktopWidget.svelte`, `tauri.conf.json`, `tray.rs`, `global_shortcut.rs`, `lib.rs`):** Added a floating, draggable, resizable translucent Desktop Widget window (`?mode=desktop-widget`, `Ctrl+Shift+E`, tray menu, and Hub top bar button) with a Compact Mini-Strip (`▾`/`▴`), always-on-top Pin (`📌`), and 3 tabs (**Live** device telemetry/notifications/clipboard/pending file consent/3-device Now Playing, **Remote** D-Pad + TV Mouse + keyboard + quick apps, and **Tools** for sending files, ringing, mirroring, audio/cam/mic, casting, and boot visibility preferences).
- **Live 3-Device Phone Media Caching & Remote Control (`network_listener.rs`, `lib.rs`, `EcosystemClipboardService.kt`):** Added `phone_media` tracking on PC Hub, `control_phone_media`, and inbound Phone `media_control` execution (`AudioManager` playback keys + volume/mute).

## [1.7.5] - 2026-12-07

### Global Background Shortcut, Zero-Window Autostart & Reliable Reboot Self-Healing
- **Global Background `Ctrl+Shift+M` TV Mouse Overlay (`global_shortcut.rs`, `TvMouseOverlay.svelte`, `tauri.conf.json`, `tray.rs`, `lib.rs`):** Added system-wide `Ctrl+Shift+M` registration via KDE Plasma 6 `org.kde.kglobalaccel` (`ecosystem-tv-mouse.desktop` + XDG `GlobalShortcuts` portal fallback) and a dedicated frameless transparent fullscreen capture overlay (`tv_mouse_overlay`), allowing you to control Android TV with your PC mouse from anywhere without ever opening the main PC Hub dashboard window.
- **Single-Instance Unix Socket IPC & Silent Boot (`global_shortcut.rs`, `lib.rs`):** Enforced single-instance startup over `~/.config/ecosystem-pc/ipc.sock` (`--toggle-tv-mouse`, `--background`, `show_main`), added `--background` to `tauri_plugin_autostart`, and added `"Control TV Mouse (Ctrl+Shift+M)"` to the tray menu.
- **Automatic TV ADB + `:8905` Restore After Reboot (`tv_adb_bridge.rs`):** Persisted known TV TCP ADB endpoints (`~/.config/ecosystem-pc/adb_known_hosts.json`), added a background mDNS `_ecosystem._tcp.local.` TV discovery browser, and automatically run `adb connect` whenever TV ADB drops so `/dev/uhid` mouse and clipboard sync restore themselves after PC or TV reboots.
- **Android Boot, Package-Replace & Wi-Fi Recovery (`BootReceiver.kt`, `EcosystemClipboardService.kt`, `LocalPeerServer.kt`, `AndroidManifest.xml`):** Added `USER_UNLOCKED` and `MY_PACKAGE_REPLACED` boot triggers, `ConnectivityManager.NetworkCallback` immediate reconnect and TV mDNS re-registration (`reregisterMdns()`) as soon as Wi-Fi connects, and Quick Settings `FloatingRemoteActivity` D-Pad / Mouse touchpad toggle (`activity_floating_remote.xml`).

## [1.7.4] - 2026-12-07

### Native Android TV Mouse Cursor (Phone & PC Mouse)
- **Native Kernel `/dev/uhid` Virtual Mouse on Android TV (`FastInputDaemon.java`, `LocalPeerServer.kt`, `FastInputClient.kt`):** Added a real HID virtual mouse (`Ecosystem Virtual Mouse`, `0x18d1:0x4ee7`) over `/dev/uhid` (with `SOURCE_MOUSE` fallback), supporting sub-pixel smooth movement, Left/Right/Middle buttons + hold-drag, vertical wheel + horizontal pan scrolling, and `mouse_hide` with zero root and zero Accessibility Service.
- **Phone → TV Mouse Controls (`remote_screen.dart`, `touchpad_screen.dart`, `mobile_home.dart`):** Added a **D-Pad | Mouse** deck toggle in TV Remote (with dotted trackpad, scroll strip, Left/Right-Back/Hide controls, and drag-lock) plus a **PC | TV** target pill on the Touchpad tab so Phone can drive either PC's mouse or Android TV's cursor seamlessly.
- **PC Mouse → Android TV Cursor (`tv_adb_bridge.rs`, `network_listener.rs`, `lib.rs`, `App.svelte`):** Added **TV Mouse · Use PC Mouse** in PC Hub's Control → Android TV view (`Ctrl+Shift+M`) and upgraded Universal Control's TV target to route PC mouse movement (with Pointer Lock + relative fallback), clicks/drag, scroll wheel, and cursor hide over ~2ms ADB `FastInputDaemon` (or encrypted WebSocket when ADB is absent).

## [1.7.3] - 2026-12-07

### Transfer Consent Pop-Ups, 3-Device Background Clipboard & Stability
- **Interactive Incoming File Transfer Pop-Up (`desktop_notify.rs`, `pairing.rs`, `network_listener.rs`):** When a paired phone/TV offers a file while PC Hub is closed to tray, Linux displays a critical KDE/FreeDesktop notification with **Accept** / **Reject** action buttons that immediately resolve `TransferManager` consent.
- **3-Device Background Auto Clipboard Without Accessibility (`FastInputDaemon.java`, `FastInputClient.kt`, `EcosystemClipboardService.kt`, `LocalPeerServer.kt`, `tv_adb_bridge.rs`, `clipboard_watcher.rs`):** Added shell-privileged `IClipboard` (`clip_get`/`clip_set`) to `FastInputDaemon` (`--tcp 8905`), auto-deployed it over ADB to both Phone and Android TV, added a lightweight `850ms` background poller in `EcosystemClipboardService` (zero Accessibility service / banking-RASP safe), and fixed bidirectional loop-free `clipboard_sync` relaying across Phone ↔ PC ↔ Android TV.
- **TV Voice Search Stability (`tv_voice.rs`, `lib.rs`, `wayland_ei.rs`):** Made `start_tv_voice_search` async and added `spawn_voice_task` fallback so triggering TV Voice Search from PC Hub never panics on the GTK main thread, plus diagnostic logging when KDE omits a portal `restore_token`.

## [1.7.2] - 2026-12-07

### Cross-Device Reliability, Background Sync & Wayland Persistence
- **KDE Wayland Portal Restore Token (`wayland_ei.rs`):** Persisted XDG RemoteDesktop `restore_token` (`~/.config/ecosystem-pc/wayland_restore_token`, mode `0600`) with `PersistMode::ExplicitlyRevoked` and automatic stale-token fallback so KDE Plasma no longer prompts for remote-control permission on every PC Hub launch.
- **Wayland Background Clipboard & 3-Way Mesh Sync (`clipboard_watcher.rs`, `network_listener.rs`, `LocalPeerServer.kt`, `MainActivity.kt`):** Added `wl-paste`/`wl-copy` Wayland clipboard backend on Linux (working reliably in the background), enabled anti-loop 3-way `clipboard_sync` relay across Phone ↔ PC ↔ Android TV, added a persistent foreground notification **Push Clipboard** action, and added automatic foreground clipboard sync on Phone focus resume.
- **Encrypted File Transfer Fix (`transfer_service.dart`, `files_screen.dart`, `network_listener.rs`, `LocalPeerServer.kt`):** Advertised bulk-only `["files.v2"]` capability on bulk transfer sockets, gated unsolicited `media_state` pushes on `"media_control"` capability and non-bulk sockets, and skipped out-of-band push frames cleanly while awaiting `auth_result`/`transfer_accept`/`transfer_done`.
- **Direct Phone ↔ TV App Shortcuts, Voice Search & TV Keyboard (`FastInputDaemon.java`, `VoiceSearchPolicy.kt`, `tv_voice.rs`, `LocalPeerServer.kt`, `remote_screen.dart`, `mobile_home.dart`):** Upgraded `FastInputDaemon` (`fast_input.dex`) with shell-privileged `launch`, `view`, `search`, `query_focus`, and `query_media` commands for direct Phone ↔ TV app launching, YouTube / Play Store / Prime Video / Netflix / Spotify / Stremio voice search, live TV focus/IME detection, and a full **TV Keyboard Bar** (`text_input { target: "tv" }` + Unicode clipboard paste fallback).
- **Bidirectional Now Playing (`tv_adb_bridge.rs`, `LocalPeerServer.kt`, `EcosystemNotificationListener.kt`, `tv_home.dart`):** Added direct TV `media_state` polling over `FastInputDaemon`, restored 5s periodic TV media fallback alongside ADB notifications, published active Phone `MediaSession` state to PC & TV, and rendered live Now Playing status on Android TV Home.
- **Haptic & Dynamic Home Widget & Quick Settings Tiles (`HapticHelper.kt`, `EcosystemMediaSessionService.kt`, `EcosystemClipboardService.kt`, `EcosystemWidgetProvider.kt`, `*TileService.kt`, `FloatingRemoteActivity.kt`):** Added per-target (`pc`/`tv`) media/volume snapshots, haptic feedback across all widget/tile/floating-remote interactions, live peer/track/volume subtitles on QS tiles and widget, mute toggle on the widget volume pill, and live volume `SeekBar` sync in `FloatingRemoteActivity`.

## [1.7.1] - 2026-12-06

### Home-Screen Widget & Quick Settings Tiles (Android 15/16)
- **Dual-Path Native -> Flutter Control Relay (`EcosystemClipboardService.kt`, `MainActivity.kt`, `clipboard_bridge.dart`, `mobile_home.dart`):** Synced `savePinnedServerKey` to Kotlin on every authenticated reconnect and added `MainActivity.dispatchNativeControlAction` fallback + `ensureConnected()` so Home-Screen Widget (`Play/Pause`, `Vol +/-`, `Target Toggle`) and Quick Settings tiles (`Quick Remote`, `Find My PC`, `Send Clipboard`) work reliably even before native FGS reconnect completes.
- **BAL-Safe Tiles & Window-Focus Clipboard Push (`SendClipboardTileService.kt`, `QuickRemoteTileService.kt`, `EcosystemWidgetProvider.kt`):** Added API 34+ `ActivityOptions.MODE_BACKGROUND_ACTIVITY_START_ALLOWED` on tile/widget `PendingIntent`s, added window-focus clipboard read in `MainActivity.onWindowFocusChanged`, and refreshed widget layout spacing (`widget_ecosystem.xml`, `ecosystem_widget_info.xml`).

### Dynamic Material You Capture & Dark/Light Contrast Polish
- **True Wallpaper & System Palette Capture (`theme_manager.dart`, `main.dart`, `theme.ts`):** Preserved Android 12+ `DynamicColorBuilder` palettes via `.harmonized()`, switched seeded fallback and PC Hub engine from `SchemeExpressive` hue-rotation to `SchemeTonalSpot`, captured Android's real dynamic primary color into `theme_sync` (`effectiveSyncSeed`), and enabled dynamic Material You `values-v31` / `values-night-v31` colors on widgets and `FloatingRemoteActivity`.
- **Dark & Light Mode Contrast Fixes (`remote_screen.dart`, `mobile_home.dart`, `touchpad_screen.dart`, `files_screen.dart`, `sidecar_screen.dart`, `App.svelte`):** Added adaptive `EcosystemSurfaceTokens` (`cardSurface`, `elevatedControl`, `dockSurface`, `mediaCardSurface`, `cardBorder`) and CSS `--m3-surface` / `--m3-card-border` tokens, eliminating inverted white dock/player slabs, sunken black cards, and hardcoded light-only text colors.

## [1.6.0] - 2026-12-06

### Phone-Mic & Closest-Mic TV Voice Search
- **Closest-Mic Arbiter (`tv_voice.rs`):** Supports **Auto (Closest)**, **Phone Mic**, and **PC Mic** modes via the new `tv_voice_search` wire event. In `Auto (Closest)`, both PC (`parec`/`pw-record` 16 kHz PCM + VAD + dBFS metering) and Phone (`SpeechRecognizer` + calibrated dBFS levels via `VoiceSearchPolicy.kt`) listen simultaneously and automatically select whichever mic is closer to the speaker.
- **PC-to-Phone Speech Offload (`TvVoiceRecognizer.kt`):** When the PC mic wins and no local STT CLI (`whisper-cli`/`vosk-transcriber`) is installed, the PC securely streams the utterance over the encrypted channel to Android 13+ `RecognizerIntent.EXTRA_AUDIO_SOURCE` (`transcribe_pcm` -> `transcribe_result`).
- **Context-Aware TV Search Execution & Prompt Auto-Detect (`tv_adb_bridge.rs`, `LocalPeerServer.kt`):** Detects Google Katniss voice prompts or app audio-input focus on TV (with a 10s cooldown), and dispatches RFC 3986 percent-encoded deep links / Katniss global search / `FastInputDaemon` input for YouTube, Spotify, Netflix, Stremio, and system search — working both via PC ADB and direct Phone -> TV P2P.
- **Phone & PC Hub Controls:** Added an inline dark-espresso TV Voice Search panel on Phone (`remote_screen.dart` + `mobile_home.dart` background/foreground handler + `tv_voice_search` Quick Action launcher) and a live TV Voice Search card + `Ctrl+K` action on PC Hub (`App.svelte`) with `Auto` / `AR` / `FR` / `EN` language pills and RTL/LTR transcript rendering.

## [1.5.0] - 2026-12-06

### TV Remote Hold-Press & Native Long-Press
- **Hold-to-Repeat Remote Keys:** Holding D-Pad arrows (`DpadUp/Down/Left/Right`), Volume (`VolumeUp/Down`), Channel (`ChannelUp/Down`), Rewind, or Fast-Forward on either the **PC Hub Control tab** or the **Phone TV Remote** fires immediately and repeats smoothly until released, with safe pointer/blur cleanup and subtle haptic ticks on mobile.
- **Native Android Long-Press (`longpress <code>`):** Added real Android `FLAG_LONG_PRESS` key injection inside `tools/fast-input/FastInputDaemon.java` (`fast_input.dex`), wired via optional `long_press` on `key_action` across PC ADB bridge, Rust protocol, Flutter TV Remote, and `LocalPeerServer.kt` for `OK` (`DpadCenter`), `Home`, `Back`, `Menu`, `Power`, and `Play/Pause`.

### Live "Now Playing on Android TV" & Playback/Volume Management
- **Real-Time TV Media Session Watcher (`tv_adb_bridge.rs`):** Polls Android TV `dumpsys media_session` and `STREAM_MUSIC` audio state every 2s (plus immediate refresh after media/volume actions), parsing multi-session priority, Unicode/Arabic titles with commas, friendly TV player names, elapsed position, mute state, and speaker volume.
- **Cross-Device TV Media Controls:** Added the live **Now Playing on Android TV** card to both the **PC Hub** (`Hub` + `Control` tabs) and the **Phone TV Remote** (`remote_screen.dart`), with full transport controls (`⏮`, `⏪`, `⏯`, `⏩`, `⏭`, `⏹`), Mute toggle, and TV Volume slider routed via `media_control { target: "tv" }` and `control_tv_media`.
- **ADB Target Classification Fix:** Fixed wireless-ADB `:5555` target classification (`classify_adb_target`) so paired phones on wireless ADB (`Pixel_9_Pro_XL`) are classified as `phone` rather than colliding with `tv`.

## [1.4.0] - 2026-12-06

### Smart Automation & Scenes
- **Trusted Wi-Fi Policy (`TrustedWifiPolicy.kt`):** Opt-in Trusted Wi-Fi SSID allowlist on Android pauses peer reconnection and local clipboard capture when away from home/work networks (fail-closed if SSID unknown or untrusted), paired with automatic tab memory (`last_active_tab`) and auto-reconnect.
- **One-Tap Scenes:** Added **Home** (clipboard sync & PC workspace) and **Movie** (TV Remote & TV audio routing) scenes across PC Hub (including `Ctrl+K` palette) and Phone.

### Time-Limited Guest Browser Remote
- Added `guest_remote.rs` and `:8901/guest/:token*` HTTP/Touchpad endpoints for zero-app browser touchpad control by guests.
- Hardened by default: off until started by the PC owner, 256-bit constant-time token, same-origin CSRF validation, mandatory interactive PC approval (`Approve` / `Deny`), single-client IP binding, strict input-only key/pointer allowlist, 15-minute auto-expiry, and instant revocation (`THREAT_MODEL.md` updated).

### Localization (EN / FR / AR + Full RTL)
- Added full **English**, **French**, and **Arabic (RTL)** translation dictionaries (`pc-client/src/lib/i18n.ts` and `mobile-tv-client/lib/core/l10n.dart`) with `dir="rtl"` / `Directionality` layout mirroring across PC Hub, Android Phone, and Android TV, plus helpful tooltips and empty-state tips.

## [1.3.0] - 2026-12-06

### Reachable From Anywhere
- **Android Quick Settings Tiles:** Added `SendClipboardTileService` (*Send Clipboard*) and `FindPcTileService` (*Find My PC*) in Android Quick Settings (`android.service.quicksettings.TileService`), paired with urgent KDE desktop + audible notifications in `desktop_notify::notify_find_pc`.
- **Android Home-Screen Widget:** Added `EcosystemWidgetProvider` (`widget_ecosystem.xml`) with one-tap home-screen launch shortcuts for **Touchpad**, **TV Remote**, and **Send File**, wired through `MainActivity.EXTRA_LAUNCH_ACTION`.
- **Phone Haptic Confirmations (`Sent ✓ Open`):** Added tactile haptics (`HapticFeedback.mediumImpact` / `lightImpact`) and floating confirmation SnackBars with quick **Open** actions across file transfers, Share Sheet drops, clipboard pushes, and Continuity photo/document captures.
- **KDE KRunner & Launcher Actions:** Added `--pick` native `kdialog`/`zenity` file-picker support to `ecosystem-send` and registered `Send File to Phone (Ecosystem)`, `Send File to Android TV (Ecosystem)`, and `[Desktop Action ...]` launcher shortcuts in `tools/linux/install_kde_integration.sh` and `install_kde_launcher`.

## [1.2.0] - 2026-12-06

### PC Hub Quick Wins
- **First-Run 60-Second Setup Wizard & Presets:** Auto-opens for unpaired PCs with live QR/PIN pairing, Short Auth Code confirmation, and one-click permission presets (`Remote only`, `Everyday`, `Everything`) mapped cleanly onto Permission Model v2 (`apply_permission_preset`).
- **Simple Mode vs. Advanced Mode:** Streamlined Simple Mode with four prominent Material 3 hero actions (**Send**, **Control**, **Cast**, **Find**), while keeping Continuity Studio and granular Security/Doctor controls under **Advanced Mode**.
- **`Ctrl+K` Command Palette:** Global quick-launch palette for ringing Phone/TV, sending files, casting clipboard links or local media, toggling Camera/Mic/Sidecar/Universal Control, running Ecosystem Doctor, and opening the Setup Wizard.
- **Upgraded Ecosystem Doctor:** Added local firewall checks (ports `8900`/`8901` on `ufw`/`firewalld`) and LAN/Wi-Fi isolation diagnostics with plain-language guidance and copyable fix commands.
- **Activity Feed & Pinned Clipboard History:** Added a unified Activity Feed (Open/Resend/Retry/Cancel) paired with a 30-entry deduplicated Clipboard History store with pinning protection and quick link casting.

## [1.1.0] - 2026-12-06

### Security Hardening & Permission Model v2
- **ScreenCast Portal Refusal Respected:** Fixed `screen_bridge.rs` to distinguish `ResponseError::Cancelled` from portal unavailability so clicking **Cancel** on the KDE/XDG ScreenCast dialog aborts cleanly (`declined`) and never falls back to `spectacle`.
- **Permission Model v2:** Expanded `PeerPermissions` with least-privilege per-device toggles (`screen`, `camera`, `mic`, `audio`, `storage`, `quick_actions`, all default `false`) and changed new-pair file transfer defaults to `ask`. Enforced on `stream_open` and continuity events with per-session PC-initiated grants.
- **Accessibility Service Guardrails:** Added a 15-minute idle auto-timeout, a persistent "Universal Control Active — Tap to Stop" notification, and automatic cursor hide/revoke on WebSocket disconnect in `EcosystemAccessibilityService.kt` & `EcosystemClipboardService.kt`.

### Trust Circle (Root-Signed Device Certificates & Gossip CRL)
- Added `trust_circle.rs` and `proto/trust_circle.json` (`trust_circle_sync`): Circle Root Ed25519 identity signs device certificates and a monotonically versioned Certificate Revocation List (CRL) with anti-rollback verification; revoking a peer on PC propagates signed revocations across connected peers.

### Ecosystem Doctor, Expanded Tests & Threat Model Refresh
- Added `doctor.rs` (`run_ecosystem_doctor`) checking all 9 runtime dependencies (PipeWire, `v4l2loopback`, GStreamer, XDG Portal, Keyring, `notify-send`, `playerctl`, `adb`, Dolphin menu) with copyable fix commands in the PC Hub Security tab.
- Expanded Rust (25 tests), real-server Python E2E, Flutter/Dart (4 tests), and Android Kotlin (6 tests) suites, refreshed `THREAT_MODEL.md`, and added `docs/DEVICE_TEST_MATRIX.md`.

## [1.0.0] - 2026-12-05

### Pure Wi-Fi Universal Control (Android Accessibility Service — Zero ADB Required)
- Added `EcosystemAccessibilityService.kt` (`remote_pointer` protocol) enabling encrypted Wi-Fi taps, swipes, Back/Home/Recents/Notifications, and direct text input without requiring wireless ADB.
- Added one-tap **Wi-Fi Cursor Access** toggle chip in the Phone Mesh sheet and dual-path dispatch from PC Hub.

### Wireless Phone Storage Browser & Phone Quick Actions
- Added `PhoneStorageHelper.kt` (`storage_list_request` / `storage_list_response`) with strict allowlisted roots (`DCIM/Camera`, `Pictures/Screenshots`, `Download`, `Documents`) and canonical-path traversal protection.
- Added the **Wireless Phone Storage Browser** in the PC Hub **Files** tab with one-click **Pull (Encrypted)** downloads streamed over AEAD `files.v2`.
- Added **Phone Quick Actions** (`device_quick_action`) directly on the PC Hub Phone card: Flashlight (Torch), Do Not Disturb, Volume −/+, and Hotspot settings.

### 60 fps Hardware-Accelerated Sidecar & KDE Plasma Polish Pack
- Upgraded `screen_bridge.rs` to probe hardware H.264 encoders (`nvh264enc`, `vaapih264enc`, `vah264enc`, `x264enc`) and default Sidecar Display to 60 fps.
- Added `tools/linux/install_kde_integration.sh` and an in-app **Install KDE Launcher** button (`~/.local/share/applications/ecosystem-pc.desktop`), plus an in-app **Check for Updates** checker powered by GitHub Releases.

## [0.9.0] - 2026-12-05

### KDE System Tray Continuity Menu, Autostart & AirDrop Quick Drop Zone
- Upgraded `tray.rs` with one-click Continuity controls (*Toggle Audio Sink*, *Toggle Continuity Camera*, *Toggle Continuity Mic*, *Find My Phone*, *Open 2-Min Pairing Window*).
- Added `~/.config/autostart/ecosystem-pc.desktop` toggle in the Security tab so Ecosystem Hub stays ready automatically on KDE Plasma login.
- Added a window-wide **AirDrop Quick Drop** drag-and-drop overlay (via Tauri v2 `onDragDropEvent`) to send or cast files dropped from Dolphin to Phone or Android TV in one click.

### Live Device Telemetry & Find My Device (Ring Phone / Ping TV)
- Added `device_telemetry` streaming Phone & TV battery percentage, charging status, Wi-Fi RSSI, and free storage to PC Hub device cards, plus a deduplicated KDE low-battery warning below 15%.
- Added `find_device` and `FindDeviceAlarm.kt` playing an alarm-channel ringtone + vibration even in Silent/DND mode with a pulsing one-tap **Stop Ringing** banner and notification action.

### Continuity Photo & Document Capture ("Import from Phone")
- Added `camera_capture` and `ContinuityCameraStreamer.captureSinglePhoto(...)` to snap upright photos or contrast-enhanced document scans from Phone straight into `~/Downloads/Ecosystem` AND the Linux PC clipboard simultaneously.

### End-to-End Encrypted TV Cast (`cast_out`) & Sidecar Gestures
- Added `EncryptedCastProxy` (`encrypted_cast_proxy.dart`) on Android TV to decrypt AEAD `cast_out` binary streams over `:8900` via a local `127.0.0.1` loopback proxy with a lock badge in `MediaReceiverScreen`.
- Upgraded `SidecarScreen` with two-finger smooth scroll (`mouse_scroll`), long-press right-click, synchronized PC Audio toggle, and a quick keyboard input sheet.

## [0.8.0] - 2026-12-05

### Wireless Continuity Microphone (`Ecosystem_Mic`) & Upright Webcam
- Added `mic_bridge.rs` creating a PipeWire virtual microphone (`Ecosystem_Mic` via `module-null-sink` + `module-remap-source`) fed by `pacat`, and `ContinuityMicStreamer.kt` capturing 48 kHz mono `VOICE_COMMUNICATION` audio over AEAD-encrypted `mic_in` WebSockets.
- Upgraded `ContinuityCameraStreamer.kt` to report Android `CameraCharacteristics.SENSOR_ORIENTATION` (`rotation` + `mirror`) in `stream_open`, applied automatically to `ffmpeg` (`/dev/video10`) and the PC Hub preview so the webcam is always upright.

### Smooth 30–60 fps PipeWire Sidecar Display
- Upgraded `screen_bridge.rs` to use the XDG Desktop Portal ScreenCast (`ashpd::desktop::screencast`) + GStreamer `pipewiresrc` pipeline for low-latency 30–60 fps desktop mirroring, with automatic KDE `spectacle` fallback.

### Universal Control Floating Cursor & Global Hotkey
- Added a live floating cursor indicator on the Phone screen driven by `universal_control_state` normalized coordinates.
- Added a `Ctrl+Shift+U` shortcut in the PC Hub to jump straight into Universal Control from any tab.

### Security & Polish Pack
- Upgraded `pairing.rs` to store and retrieve the PC Hub Ed25519 identity key via KDE KWallet / FreeDesktop Secret Service (`secret-tool`), with graceful fallback to `0600` local key files and a live keyring badge in the Security tab.
- Added AEAD-encrypted `cast_out` binary media streaming over `:8900` (`stream_open { stream_kind: "cast_out", token }`) alongside existing `/media/:token` playback.

## [0.7.0] - 2026-12-05

### PipeWire Virtual Audio Sink (AirPlay-Style Routing)
- Added `audio_bridge.rs` creating a named PipeWire null sink (`Ecosystem_Audio`) and streaming 20 ms 48 kHz stereo PCM chunks over dedicated AEAD-encrypted binary WebSockets (`stream_open { stream_kind: "audio_out" }`).
- Added `AudioStreamPlayer.kt` on Android Phone & Android TV playing encrypted PCM directly via low-latency `AudioTrack`.

### Continuity Camera & Virtual Webcam (`v4l2loopback`)
- Added `ContinuityCameraStreamer.kt` (Android Camera2 YUV_420_888 → AEAD-encrypted MJPEG stream with live front/back lens flip) and `camera_bridge.rs` piping frames into `/dev/video10` (`v4l2loopback` via `ffmpeg`) + live PC Hub preview.
- Added `tools/linux/setup_v4l2loopback.sh` for one-step Linux virtual webcam module loading.

### Universal Control & Sidecar Display
- Added `universal_control.rs` + PC Hub pointer-lock capture pad to hop mouse and keyboard control onto Phone or Android TV and release with `Esc`.
- Added `screen_bridge.rs` (KDE Wayland `spectacle` encrypted JPEG stream) and Flutter `SidecarScreen` (`sidecar_screen.dart`) for live desktop mirroring with direct touch-to-mouse control.
- Added dedicated **Continuity Studio** tab in the PC Hub UI and quick-launch chips in the Phone Mesh sheet.

## [0.6.0] - 2026-12-05

### Continuity & Handoff
- **URL & Text Handoff (`handoff_activity`):** Share any web link from Chrome/YouTube/Android Share Sheet (`ACTION_SEND` `text/plain`) straight to your Linux PC browser (with strict `http://`/`https://` validation and native KDE toast), or paste a URL on PC to trigger an instant "Continue from PC" notification on Android.
- **Native KDE Notifications + Inline Quick Reply & Dismiss:** Mirrored phone notifications now fire native `org.freedesktop.Notifications` popups on Linux with one-click **Dismiss on Phone**, plus inline Android `RemoteInput` **Quick Reply** directly from the PC Hub.

### AirDrop-Grade Quick Share (KDE Dolphin)
- Added `ecosystem-send` CLI binary and KDE Dolphin service menu (`tools/kde/install_dolphin_menu.sh`) exposing right-click **Send via Ecosystem → Send to Phone / Send to Android TV**.
- Completed `files.v2` encrypted transfers now display native KDE desktop notifications with **Open File** and **Open Folder** actions.

### Bidirectional MPRIS2 Media Sync
- Added `mpris_bridge.rs` polling Linux MPRIS2 (`playerctl`) + PipeWire volume (`pactl`) and broadcasting live `media_state` to paired peers.
- Added a live **Now Playing** control pill in both the Phone app and PC Hub sending `media_control` (`play_pause`, `next`, `previous`, volume) bidirectionally over AEAD.

### Universal Rich Clipboard
- Upgraded both PC (`clipboard_watcher.rs`) and Android (`EcosystemClipboardService.kt`) to SHA-256 content-hash echo suppression and **PNG/JPEG image clipboard synchronization** (via `arboard` + `image` on PC and Android `FileProvider` URIs on Phone).

## [0.5.0] - 2026-12-05

### Added
- **Protocol Versioning & Capability Negotiation (M1):** Added `proto: {major, minor}` (`1.1`) and `caps` (`input`, `clipboard`, `notifications`, `cast`, `files.v2`, `tv_adb`) to `auth_challenge` and `key_exchange`, cryptographically bound via SHA-256 of canonical JSON into both handshake signatures to prevent downgrade attacks.
- **Typed Protocol Errors (`proto/error.json`):** Added envelope `id`/`ref` correlation and typed error replies (`E_PROTOCOL_VERSION`, `E_UNSUPPORTED_TYPE`, `E_BAD_REQUEST`, `E_FORBIDDEN`, `E_BUSY`, `E_TOO_LARGE`). Major version mismatches receive `E_PROTOCOL_VERSION` with `supported_range` before socket close; legacy v1.0 clients fall back to baseline capabilities (`cast`, `clipboard`, `input`).
- **Two-Channel AEAD-Encrypted Resumable File Transfer (M2):** Added `proto/transfer.json`, Rust `transfer.rs`, Dart `transfer_service.dart`, and Kotlin `LocalPeerServer.kt` support for raw binary AEAD chunk frames (`[u32 counter][ChaCha20-Poly1305 ciphertext]`, 256 KiB chunks), `.part` + metadata crash-safe resume, SHA-256 verification, filename sanitization, `create_new` collision avoidance, concurrency/size caps, and `deny`/`ask`/`allow` file consent modes.
- **Android Background Reliability & Share Sheet (M3):** Held `MulticastLock`, low-latency `WifiLock`, and timed partial `WakeLock` during active sessions in `EcosystemClipboardService.kt`; added `ACTION_SEND` / `ACTION_SEND_MULTIPLE` (`*/*`) Share Sheet handling in `MainActivity.kt`; un-ignored Gradle wrapper files in `android/.gitignore`.
- **Hardening, Shared Vectors & Repo Hygiene (M4):** Added `proto/test-vectors/secure_channel.json` verified across Rust, Dart, Kotlin, and Python; added 6-digit Short Authentication Code (SAC) from `channel_binding`; added per-IP + per-device PIN rate limiting, 5s pre-auth deadline, 16-socket unauthenticated cap, and 1 MiB WebSocket frame limits; added `LICENSE`, `SECURITY.md`, `THREAT_MODEL.md`, `CHANGELOG.md`, and `.github/dependabot.yml`.

### Removed
- Removed legacy plaintext HTTP file endpoints (`/upload`, `/files`, `/downloads/:name`) from `:8901` in both Rust `media_server.rs` and Kotlin `LocalPeerServer.kt`. Port `:8901` now serves only IP-bound, session-revocable `/media/:token` casting streams.

## [0.4.0] - 2026-12-04
- Material 3 Expressive UI refresh across PC Hub, Android Phone, and Android TV.

## [0.3.0] - 2026-12-04
- Added X25519 + ChaCha20-Poly1305 AEAD transport, mutual Ed25519 auth, timed pairing approval, per-device permissions, Android Keystore wrapping, and CI test gates.

## [0.1.0] - 2026-12-03
- Initial monorepo release: Tauri v2 PC Hub (Wayland `libei` / Enigo), Flutter Phone & Android TV clients, and Python test harness.
