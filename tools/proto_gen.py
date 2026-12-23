#!/usr/bin/env python3
"""Protocol schema drift checker & codegen helper driven from `/proto/*.json`.

Verifies event variant names, required payload fields, envelope fields (`id`, `ref`),
handshake `proto`/`caps` negotiation fields, and typed error codes across:
  - `/proto/events.json`, `/proto/error.json`, `/proto/transfer.json`, `/proto/pairing.json`
  - Rust (`pc-client/src-tauri/src/protocol.rs`)
  - Dart (`mobile-tv-client/lib/core/protocol.dart`)
  - Generated TypeScript (`pc-client/src/lib/protocol_types.generated.ts`)
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EVENTS_SCHEMA = ROOT / "proto" / "events.json"
ERROR_SCHEMA = ROOT / "proto" / "error.json"
TRANSFER_SCHEMA = ROOT / "proto" / "transfer.json"
RUST_PROTO = ROOT / "pc-client" / "src-tauri" / "src" / "protocol.rs"
DART_PROTO = ROOT / "mobile-tv-client" / "lib" / "core" / "protocol.dart"
TS_GENERATED = ROOT / "pc-client" / "src" / "lib" / "protocol_types.generated.ts"


def load_schema_spec() -> tuple[list[str], dict[str, list[str]], list[str]]:
    schema = json.loads(EVENTS_SCHEMA.read_text(encoding="utf-8"))
    enum_types = list(schema["properties"]["type"]["enum"])
    branch_fields: dict[str, list[str]] = {}
    for branch in schema["oneOf"]:
        t = branch["properties"]["type"]["const"]
        branch_fields[t] = list(branch.get("required", []))
    if set(enum_types) != set(branch_fields.keys()):
        raise SystemExit(
            f"proto/events.json mismatch: enum={sorted(enum_types)} vs oneOf={sorted(branch_fields.keys())}"
        )

    err_schema = json.loads(ERROR_SCHEMA.read_text(encoding="utf-8"))
    error_codes = list(err_schema["properties"]["code"]["enum"])

    # Verify transfer.json stays a strict subset of events.json
    transfer_schema = json.loads(TRANSFER_SCHEMA.read_text(encoding="utf-8"))
    transfer_types = set(transfer_schema["properties"]["type"]["enum"])
    missing_in_events = sorted(transfer_types - set(enum_types))
    if missing_in_events:
        raise SystemExit(f"proto/transfer.json types missing in events.json: {missing_in_events}")

    return enum_types, branch_fields, error_codes


def render_ts(
    event_types: list[str],
    branch_fields: dict[str, list[str]],
    error_codes: list[str],
) -> str:
    union = " |\n".join(f'  | "{t}"' for t in event_types)
    err_union = " |\n".join(f'  | "{c}"' for c in error_codes)
    fields_map = "".join(
        f'  "{t}": {json.dumps(branch_fields[t])},\n' for t in event_types
    )
    return (
        "// AUTO-GENERATED from /proto/events.json & /proto/error.json via `python3 tools/proto_gen.py --write`.\n"
        "// Do not edit by hand.\n\n"
        f"export type EcosystemEventType =\n{union};\n\n"
        "export const ECOSYSTEM_EVENT_TYPES: readonly EcosystemEventType[] = [\n"
        + "".join(f'  "{t}",\n' for t in event_types)
        + "] as const;\n\n"
        f"export type EcosystemErrorCode =\n{err_union};\n\n"
        "export const ECOSYSTEM_ERROR_CODES: readonly EcosystemErrorCode[] = [\n"
        + "".join(f'  "{c}",\n' for c in error_codes)
        + "] as const;\n\n"
        "export const ECOSYSTEM_REQUIRED_FIELDS: Record<EcosystemEventType, readonly string[]> = {\n"
        + fields_map
        + "} as const;\n"
    )


def check_sync(
    event_types: list[str],
    branch_fields: dict[str, list[str]],
    error_codes: list[str],
) -> list[str]:
    errors: list[str] = []
    optional_ws_only = {"file_transfer"}
    required_ws = set(event_types) - optional_ws_only

    # --- Rust protocol.rs checks ---
    rust_src = RUST_PROTO.read_text(encoding="utf-8")
    rust_blocks = re.findall(
        r'#\[serde\(rename\s*=\s*"([a-z_]+)"\)\]\s*[A-Za-z0-9_]+\s*\{([^}]*)\}',
        rust_src,
        flags=re.DOTALL,
    )
    rust_map: dict[str, str] = {name: body for name, body in rust_blocks}
    missing_rust = sorted(required_ws - set(rust_map.keys()))
    if missing_rust:
        errors.append(f"Rust protocol.rs missing event variants: {missing_rust}")

    for ev_name, req_fields in branch_fields.items():
        if ev_name in optional_ws_only or ev_name not in rust_map:
            continue
        body = rust_map[ev_name]
        for field in req_fields:
            if not re.search(rf"\b{re.escape(field)}\s*:", body):
                errors.append(f"Rust protocol.rs variant '{ev_name}' missing required field '{field}'")

    for hello_ev in ("auth_challenge", "key_exchange"):
        if hello_ev in rust_map:
            for opt_field in ("proto", "caps"):
                if not re.search(rf"\b{opt_field}\s*:", rust_map[hello_ev]):
                    errors.append(f"Rust protocol.rs variant '{hello_ev}' missing negotiation field '{opt_field}'")

    for env_field in ("id", "ref_id"):
        if not re.search(rf"\b{env_field}\s*:", rust_src):
            errors.append(f"Rust protocol.rs WireEnvelope missing field '{env_field}'")

    for code in error_codes:
        if f'"{code}"' not in rust_src:
            errors.append(f"Rust protocol.rs missing error code constant '{code}'")

    # --- Dart protocol.dart checks ---
    dart_src = DART_PROTO.read_text(encoding="utf-8")
    dart_client_sent = {
        "mouse_move",
        "mouse_click",
        "mouse_scroll",
        "text_input",
        "clipboard_sync",
        "key_action",
        "key_exchange",
        "encrypted_frame",
        "auth_response",
        "pair_request",
        "cast_intent",
        "notification_mirror",
        "launch_app",
        "transfer_offer",
        "transfer_accept",
        "transfer_reject",
        "transfer_open",
        "transfer_progress",
        "transfer_cancel",
        "transfer_done",
        "handoff_activity",
        "notification_action",
        "media_control",
        "device_telemetry",
        "find_device",
        "camera_capture",
        "remote_pointer",
        "device_quick_action",
        "storage_list_request",
        "storage_list_response",
        "trust_circle_sync",
        "audio_stream_control",
        "mic_stream_control",
        "camera_stream_control",
        "display_stream_control",
        "stream_open",
        "universal_control_state",
        "tv_voice_search",
        "theme_sync",
        "desk_apps_request",
        "desk_app_launch",
        "desk_capture",
        "desk_power",
        "desk_signature",
        "desk_input_heartbeat",
        "error",
    }
    dart_events = set(re.findall(r"type:\s*'([a-z_]+)'", dart_src))
    missing_dart = sorted(dart_client_sent - dart_events)
    if missing_dart:
        errors.append(f"Dart protocol.dart missing constructors: {missing_dart}")

    for ev_name in sorted(dart_client_sent):
        if ev_name not in dart_events:
            continue
        for field in branch_fields.get(ev_name, []):
            if f"'{field}'" not in dart_src:
                errors.append(f"Dart protocol.dart missing required field '{field}' for '{ev_name}'")

    for field in ("'proto'", "'caps'", "'id'", "'ref'"):
        if field not in dart_src:
            errors.append(f"Dart protocol.dart missing field {field}")

    for code in error_codes:
        if f"'{code}'" not in dart_src:
            errors.append(f"Dart protocol.dart missing error code '{code}'")

    # --- Generated TypeScript check ---
    expected_ts = render_ts(event_types, branch_fields, error_codes)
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

    event_types, branch_fields, error_codes = load_schema_spec()
    if args.write:
        TS_GENERATED.write_text(
            render_ts(event_types, branch_fields, error_codes),
            encoding="utf-8",
        )
        print(
            f"Wrote {TS_GENERATED.relative_to(ROOT)} ({len(event_types)} event types, {len(error_codes)} error codes)"
        )

    if args.check or not args.write:
        errors = check_sync(event_types, branch_fields, error_codes)
        if errors:
            for e in errors:
                print(f"ERROR: {e}", file=sys.stderr)
            sys.exit(1)
        print(
            f"OK: Rust, Dart, and TypeScript event types, negotiation fields, and error codes match /proto/*.json ({len(event_types)} types)"
        )


if __name__ == "__main__":
    main()
