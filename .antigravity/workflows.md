# Ecosystem Implementation Workflows

## Phase 1: Contracts & Testbed
- Canonical schemas live in `proto/`:
  - `events.json` (unified tagged union for all runtime messages)
  - `discovery.json`, `input_events.json`, `clipboard.json`, `pairing.json`, `cast_intent.json`
- Verify anytime with:
  ```bash
  python3 tools/test-harness/schema_validator.py
  ```

## Phase 2: Local Discovery & Pairing
- PC advertises `_ecosystem._tcp.local.` on port `8900` via `mdns-sd`.
- Mobile/TV scans `_ecosystem._tcp` via `nsd`.
- Pairing uses a 6-digit one-time PIN followed by Ed25519 public key exchange.

## Phase 3: Core Features
- **Touchpad & Remote**: Phone -> PC (`enigo`) / TV (D-Pad `FocusNode` + `KeyEvent`).
- **Universal Clipboard**: Phone (`ForegroundService`) <-> PC (`arboard`).
- **LAN Media Cast**: Sender (`axum` HTTP range server on `:8901`) -> TV (`media_kit`).

## Phase 4: Integration Verification
- Start mock server:
  ```bash
  python3 tools/test-harness/mock_server.py --port 8900 --pin 123456
  ```
- Run latency benchmark:
  ```bash
  python3 tools/test-harness/latency_bench.py --count 200
  ```
- Run full E2E QA suite:
  ```bash
  python3 tools/test-harness/test_e2e.py
  ```
