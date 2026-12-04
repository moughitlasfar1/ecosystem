#!/usr/bin/env python3
"""Protocol schema drift checker & codegen helper driven from `/proto/events.json`.

Usage:
  python3 tools/proto_gen.py --check    # Verify Rust, Dart & TypeScript match `/proto/events.json`
  python3 tools/proto_gen.py --write    # Regenerate `pc-client/src/lib/protocol_types.generated.ts`
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EVENTS_SCHEMA = ROOT / "proto" / "events.json"
RUST_PROTO = ROOT / "pc-client" / "src-tauri" / "src" / "protocol.rs"
DART_PROTO = ROOT / "mobile-tv-client" / "lib" / "core" / "protocol.dart"
TS_GENERATED = ROOT / "pc-client" / "src" / "lib" / "protocol_types.generated.ts"


def load_event_types() -> list[str]:
    schema = json.loads(EVENTS_SCHEMA.read_text(encoding="utf-8"))
    enum_types = list(schema["properties"]["type"]["enum"])
    one_of_types = [
        branch["properties"]["type"]["const"] for branch in schema["oneOf"]
    ]
    if set(enum_types) != set(one_of_types):
        raise SystemExit(
            f"proto/events.json mismatch: enum={sorted(enum_types)} vs oneOf={sorted(one_of_types)}"
        )
    return enum_types


def render_ts(event_types: list[str]) -> str:
    union = " |\n".join(f'  | "{t}"' for t in event_types)
    return (
        "// AUTO-GENERATED from /proto/events.json via `python3 tools/proto_gen.py --write`.\n"
        "// Do not edit by hand.\n\n"
        f"export type EcosystemEventType =\n{union};\n\n"
        "export const ECOSYSTEM_EVENT_TYPES: readonly EcosystemEventType[] = [\n"
        + "".join(f'  "{t}",\n' for t in event_types)
        + "] as const;\n"
    )


def check_sync(event_types: list[str]) -> list[str]:
    errors: list[str] = []
    # Events that are purely HTTP-side optional metadata are allowed to be omitted in Rust/Dart WS enums
    optional_ws_only = {"file_transfer"}
    required_ws = set(event_types) - optional_ws_only

    rust_src = RUST_PROTO.read_text(encoding="utf-8")
    rust_events = set(re.findall(r'#\[serde\(rename\s*=\s*"([a-z_]+)"\)\]', rust_src))
    missing_rust = sorted(required_ws - rust_events)
    if missing_rust:
        errors.append(f"Rust protocol.rs missing event variants: {missing_rust}")

    dart_src = DART_PROTO.read_text(encoding="utf-8")
    dart_events = set(re.findall(r"type:\s*'([a-z_]+)'", dart_src))
    # DiscoveryBeacon, PairResponse, AuthChallenge, AuthResult, Ack are server->client
    dart_client_sent = {
        "mouse_move",
        "mouse_click",
        "mouse_scroll",
        "text_input",
        "clipboard_sync",
        "key_action",
        "auth_response",
        "pair_request",
        "cast_intent",
        "notification_mirror",
        "launch_app",
    }
    missing_dart = sorted(dart_client_sent - dart_events)
    if missing_dart:
        errors.append(f"Dart protocol.dart missing client message constructors: {missing_dart}")

    expected_ts = render_ts(event_types)
    if not TS_GENERATED.exists() or TS_GENERATED.read_text(encoding="utf-8") != expected_ts:
        errors.append(
            f"{TS_GENERATED.relative_to(ROOT)} is out of date; run `python3 tools/proto_gen.py --write`"
        )

    return errors


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--write", action="store_true")
    args = parser.parse_args()

    event_types = load_event_types()
    if args.write:
        TS_GENERATED.write_text(render_ts(event_types), encoding="utf-8")
        print(f"Wrote {TS_GENERATED.relative_to(ROOT)} ({len(event_types)} event types)")

    if args.check or not args.write:
        errors = check_sync(event_types)
        if errors:
            for e in errors:
                print(f"ERROR: {e}", file=sys.stderr)
            sys.exit(1)
        print(f"OK: Rust, Dart, and TypeScript protocol definitions match /proto/events.json ({len(event_types)} types)")


if __name__ == "__main__":
    main()
