# Ecosystem Workspace — Agent Rules & Delegation Map

This monorepo implements a local-first cross-device ecosystem across **PC (Windows/Linux)**, **Android Phone**, and **Android TV** over LAN (`_ecosystem._tcp.local.` + WebSocket port `8900`).

## Architecture Invariants

1. **Schema-First Contracts (`/proto/`)**: Every wire message exchanged between Rust (`pc-client/src-tauri/src/protocol.rs`), Dart (`mobile-tv-client/lib/core/protocol.dart`), TypeScript (`pc-client/src/lib/types.ts`), and Python (`tools/test-harness/`) MUST conform to `/proto/events.json` and the companion schemas in `/proto/`.
2. **Envelope Fields**: All messages carry `"type"`, `"device_id"`, and `"timestamp"` (Unix epoch milliseconds).
3. **Echo Suppression**: Clipboard synchronization MUST track the last remotely applied payload hash/value to prevent infinite broadcast loops between PC and Android.
4. **LAN-Only Streaming**: Media casting (`cast_intent`) streams directly over local HTTP from sender to receiver without cloud uploads.
5. **Verification**: After any protocol or transport change, run `python3 tools/test-harness/test_e2e.py` to validate schemas, pairing handshake, input dispatch, clipboard sync, cast intents, and latency budgets.

## Specialist Agent Profiles

See `.antigravity/agents.json` for domain ownership:
- **Protocol & Network Agent**: `/proto/`, mDNS (`mdns-sd` / `nsd`), WebSocket framing.
- **Systems & Desktop Agent**: `/pc-client/` (Tauri v2, `enigo`, `arboard`, `axum`, Svelte UI).
- **Android & TV Agent**: `/mobile-tv-client/` (Flutter Phone/Leanback TV, Kotlin `ForegroundService`).
- **QA & Integration Agent**: `/tools/test-harness/` (mock server, schema validator, latency benchmark, E2E suite).
