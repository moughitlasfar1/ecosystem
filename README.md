# Ecosystem Workspace

A unified multi-platform monorepo connecting **PC (Windows/Linux)**, **Android Phone**, and **Android TV** over LAN (`_ecosystem._tcp.local.` + WebSocket port `8900`).

## Repository Layout

```text
ecosystem-workspace/
├── AGENTS.md                       # Antigravity workspace rules & invariants
├── .agents/rules/                  # Schema-first protocol contract rule
├── .antigravity/                   # Agent team delegation & phase workflows
├── proto/                          # Canonical JSON Schema (Draft 2020-12) contracts
│   ├── events.json                 # Unified tagged-union wire message schema
│   ├── discovery.json
│   ├── input_events.json
│   ├── clipboard.json
│   ├── pairing.json
│   └── cast_intent.json
├── pc-client/                      # Tauri v2 (Rust backend + Svelte/Vite UI)
│   ├── src-tauri/src/              # mDNS, WebSocket (:8900), enigo, arboard, pairing, axum (:8901), tray
│   └── src/                        # Desktop Hub UI
├── mobile-tv-client/               # Unified Flutter app (Android Phone + Android TV)
│   ├── android/                    # Phone + Leanback manifest, Kotlin ForegroundService clipboard bridge
│   └── lib/                        # core/ (nsd, ws, Ed25519 pairing), mobile/ (touchpad, remote), tv/ (D-pad, media_kit)
└── tools/test-harness/             # Zero-dependency Python 3 mock server, validator, benchmark & E2E tests
```

## Quick Verification (Works Immediately with Python 3)

```bash
# 1. Validate all /proto JSON schemas and sample messages
python3 tools/test-harness/schema_validator.py

# 2. Run the full E2E QA integration suite
python3 tools/test-harness/test_e2e.py

# 3. Benchmark WebSocket input event latency
python3 tools/test-harness/latency_bench.py --count 200

# 4. Run a standalone mock PC receiver on port 8900 (PIN: 123456)
python3 tools/test-harness/mock_server.py --port 8900 --pin 123456
```

## Building Native Targets

### PC Client (`pc-client/`)
Prerequisites:
- Rust & Cargo
- Node.js & npm (for Svelte/Vite + `@tauri-apps/cli`)
- Linux native libraries:
  - **Arch Linux (Wayland/X11)**: `sudo pacman -S --needed base-devel webkit2gtk-4.1 libappindicator-gtk3 libxkbcommon libei nodejs npm` (`enigo` 0.6 uses native Wayland `libei_tokio` + pure-Rust `x11rb`, so `xdotool` is optional)
  - **Ubuntu/Debian**: `sudo apt-get install -y build-essential pkg-config libglib2.0-dev libgtk-3-dev libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxkbcommon-dev`

Run in development:
```bash
cd pc-client
npm install
npm run tauri dev
```

### Mobile & Android TV Client (`mobile-tv-client/`)
Prerequisites:
- Flutter SDK (3.22+ / Dart 3.4+) & Android SDK

Generate remaining Android/Gradle wrapper files if needed and run:
```bash
cd mobile-tv-client
flutter create . --platforms=android
flutter pub get
flutter run
```
