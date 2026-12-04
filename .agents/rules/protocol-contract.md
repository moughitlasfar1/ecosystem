---
description: Enforce schema-first wire protocol parity across Rust, Dart, TypeScript, and Python.
---

# Protocol Contract Rule

When adding, renaming, or changing any network message field:

1. Update the canonical JSON Schema in `proto/events.json` (and the relevant domain schema in `proto/`).
2. Update matching types in:
   - `pc-client/src-tauri/src/protocol.rs`
   - `pc-client/src/lib/types.ts`
   - `mobile-tv-client/lib/core/protocol.dart`
3. Run `python3 tools/test-harness/test_e2e.py` to confirm schema validation and end-to-end serialization pass.
