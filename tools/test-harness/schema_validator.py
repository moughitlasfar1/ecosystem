#!/usr/bin/env python3
"""Schema validator for `/proto/*.json` contracts.

Zero external dependencies: parses all JSON Schema files in `/proto/` and validates
messages against required fields, primitive types, enums, const discriminators,
regex patterns, minimum/maximum bounds, and `oneOf` union branches.
"""

from __future__ import annotations

import json
import re
import sys
from pathlib import Path
from typing import Any

PROTO_DIR = Path(__file__).resolve().parents[2] / "proto"


def _check_type(value: Any, expected: str) -> bool:
    if expected == "object":
        return isinstance(value, dict)
    if expected == "string":
        return isinstance(value, str)
    if expected == "integer":
        return isinstance(value, int) and not isinstance(value, bool)
    if expected == "number":
        return isinstance(value, (int, float)) and not isinstance(value, bool)
    if expected == "boolean":
        return isinstance(value, bool)
    if expected == "array":
        return isinstance(value, list)
    return True


def validate_against_schema(instance: Any, schema: dict[str, Any], path: str = "$") -> list[str]:
    errors: list[str] = []

    if "const" in schema and instance != schema["const"]:
        errors.append(f"{path}: expected const {schema['const']!r}, got {instance!r}")
        return errors

    if "type" in schema and not _check_type(instance, schema["type"]):
        errors.append(f"{path}: expected type {schema['type']}, got {type(instance).__name__}")
        return errors

    if "enum" in schema and instance not in schema["enum"]:
        errors.append(f"{path}: value {instance!r} not in enum {schema['enum']}")

    if isinstance(instance, str):
        if "minLength" in schema and len(instance) < schema["minLength"]:
            errors.append(f"{path}: string length < minLength {schema['minLength']}")
        if "pattern" in schema and not re.search(schema["pattern"], instance):
            errors.append(f"{path}: {instance!r} does not match pattern {schema['pattern']!r}")

    if isinstance(instance, (int, float)) and not isinstance(instance, bool):
        if "minimum" in schema and instance < schema["minimum"]:
            errors.append(f"{path}: {instance} < minimum {schema['minimum']}")
        if "maximum" in schema and instance > schema["maximum"]:
            errors.append(f"{path}: {instance} > maximum {schema['maximum']}")

    if isinstance(instance, dict):
        for req in schema.get("required", []):
            if req not in instance:
                errors.append(f"{path}: missing required field {req!r}")

        props = schema.get("properties", {})
        for key, prop_schema in props.items():
            if key in instance:
                errors.extend(validate_against_schema(instance[key], prop_schema, f"{path}.{key}"))

        if schema.get("additionalProperties") is False:
            unknown = set(instance.keys()) - set(props.keys())
            if unknown:
                errors.append(f"{path}: unexpected additionalProperties {sorted(unknown)}")

    if "oneOf" in schema:
        matches = 0
        for branch in schema["oneOf"]:
            if not validate_against_schema(instance, branch, path):
                matches += 1
        if matches != 1:
            errors.append(f"{path}: expected exactly 1 matching oneOf branch, matched {matches}")

    return errors


def load_schemas() -> dict[str, dict[str, Any]]:
    schemas: dict[str, dict[str, Any]] = {}
    for schema_file in sorted(PROTO_DIR.glob("*.json")):
        schemas[schema_file.name] = json.loads(schema_file.read_text(encoding="utf-8"))
    return schemas


def main() -> int:
    schemas = load_schemas()
    if not schemas:
        print(f"ERROR: No schema files found in {PROTO_DIR}")
        return 1

    events_schema = schemas["events.json"]
    print(f"Loaded {len(schemas)} JSON schemas from {PROTO_DIR}: {', '.join(schemas.keys())}")

    sample_messages = [
        {"type": "mouse_move", "device_id": "phone-1", "timestamp": 1700000000000, "dx": 12.5, "dy": -4.0},
        {"type": "mouse_click", "device_id": "phone-1", "timestamp": 1700000000001, "button": "left", "state": "click"},
        {"type": "mouse_scroll", "device_id": "phone-1", "timestamp": 1700000000002, "dx": 0, "dy": -3},
        {"type": "text_input", "device_id": "phone-1", "timestamp": 1700000000003, "text": "hello"},
        {"type": "clipboard_sync", "device_id": "pc-1", "timestamp": 1700000000004, "mime_type": "text/plain", "payload": "copied!"},
        {"type": "key_action", "device_id": "phone-1", "timestamp": 1700000000005, "key": "DpadCenter"},
        {
            "type": "key_action",
            "device_id": "phone-1",
            "timestamp": 1700000000005,
            "key": "DpadCenter",
            "long_press": True,
        },
        {
            "type": "discovery_beacon",
            "device_id": "pc-1",
            "timestamp": 1700000000006,
            "device_name": "Workstation",
            "device_type": "pc",
            "ip": "192.168.1.42",
            "port": 8900,
            "fingerprint": "abcdef123456",
        },
        {
            "type": "auth_challenge",
            "device_id": "pc-1",
            "timestamp": 1700000000006,
            "nonce": "N" * 44,
            "ephemeral_pubkey": "E" * 44,
            "server_pubkey": "K" * 44,
            "server_signature": "S" * 88,
            "proto": {"major": 1, "minor": 1},
            "caps": ["cast", "clipboard", "files.v2", "input", "notifications", "tv_adb"],
        },
        {
            "type": "key_exchange",
            "device_id": "phone-1",
            "timestamp": 1700000000006,
            "ephemeral_pubkey": "E" * 44,
            "client_nonce": "C" * 44,
            "proto": {"major": 1, "minor": 1},
            "caps": ["cast", "clipboard", "files.v2", "input", "notifications"],
        },
        {
            "type": "encrypted_frame",
            "device_id": "phone-1",
            "timestamp": 1700000000006,
            "counter": 0,
            "ciphertext": "Z" * 32,
        },
        {
            "type": "auth_response",
            "device_id": "phone-1",
            "timestamp": 1700000000006,
            "signature": "S" * 88,
        },
        {
            "type": "auth_result",
            "device_id": "pc-1",
            "timestamp": 1700000000006,
            "authenticated": True,
            "session_token": "a" * 64,
        },
        {
            "type": "pair_request",
            "device_id": "phone-1",
            "timestamp": 1700000000007,
            "pin": "123456",
            "device_name": "Pixel",
            "device_type": "phone",
            "public_key": "A" * 44,
            "signature": "S" * 88,
        },
        {
            "type": "pair_response",
            "device_id": "pc-1",
            "timestamp": 1700000000008,
            "accepted": True,
            "public_key": "B" * 44,
            "session_token": "b" * 64,
        },
        {
            "type": "auth_challenge",
            "device_id": "pc-1",
            "timestamp": 1700000000006,
            "nonce": "N" * 44,
            "ephemeral_pubkey": "E" * 44,
            "server_pubkey": "K" * 44,
            "server_signature": "S" * 88,
            "proto": {"major": 1, "minor": 1},
            "caps": ["trust_circle"],
            "device_cert": {"circle_id": "circle-abcdef12", "device_id": "pc-1"},
        },
        {
            "type": "auth_response",
            "device_id": "phone-1",
            "timestamp": 1700000000006,
            "signature": "S" * 88,
            "device_cert": {"circle_id": "circle-abcdef12", "device_id": "phone-1"},
        },
        {
            "type": "pair_response",
            "device_id": "pc-1",
            "timestamp": 1700000000008,
            "accepted": True,
            "public_key": "B" * 44,
            "session_token": "b" * 64,
            "trust_circle_sync": {"circle_id": "circle-abcdef12", "crl_version": 1},
        },
        {
            "type": "cast_intent",
            "device_id": "pc-1",
            "timestamp": 1700000000009,
            "url": "http://192.168.1.42:8901/media/demo",
            "media_type": "video",
            "action": "play",
            "title": "Demo.mp4",
            "position_ms": 0,
        },
        {
            "type": "notification_mirror",
            "device_id": "phone-1",
            "timestamp": 1700000000010,
            "notification_id": "0|com.whatsapp|42|null|10234",
            "package_name": "com.whatsapp",
            "app_name": "WhatsApp",
            "title": "Alex",
            "body": "Are we still on for 7pm?",
            "category": "msg",
            "dismissed": False,
            "can_reply": True,
            "reply_label": "Reply",
        },
        {
            "type": "handoff_activity",
            "device_id": "phone-1",
            "timestamp": 1700000000010,
            "activity_type": "url",
            "url": "https://example.com/article",
            "title": "Great Read",
            "auto_open": True,
        },
        {
            "type": "notification_action",
            "device_id": "pc-1",
            "timestamp": 1700000000010,
            "notification_id": "0|com.whatsapp|42|null|10234",
            "action": "reply",
            "reply_text": "On my way!",
        },
        {
            "type": "media_state",
            "device_id": "pc-1",
            "timestamp": 1700000000010,
            "player": "Spotify",
            "status": "playing",
            "title": "Midnight City",
            "artist": "M83",
            "volume": 0.65,
        },
        {
            "type": "media_state",
            "device_id": "pc-1",
            "timestamp": 1700000000010,
            "target": "tv",
            "player": "YouTube",
            "package_name": "com.google.android.youtube.tv",
            "status": "playing",
            "title": "Documentary",
            "artist": "Channel",
            "volume": 0.26,
            "position_ms": 12000,
            "muted": False,
        },
        {
            "type": "media_control",
            "device_id": "phone-1",
            "timestamp": 1700000000010,
            "action": "play_pause",
        },
        {
            "type": "media_control",
            "device_id": "phone-1",
            "timestamp": 1700000000010,
            "action": "rewind",
            "target": "tv",
        },
        {
            "type": "device_telemetry",
            "device_id": "phone-1",
            "timestamp": 1700000000010,
            "device_type": "phone",
            "battery_pct": 84,
            "charging": True,
            "wifi_rssi": -54,
            "storage_free_mb": 42000,
        },
        {
            "type": "find_device",
            "device_id": "pc-1",
            "timestamp": 1700000000010,
            "action": "ring",
            "target": "phone",
            "message": "Ring from CachyOS",
        },
        {
            "type": "camera_capture",
            "device_id": "pc-1",
            "timestamp": 1700000000010,
            "action": "request",
            "mode": "document",
            "facing": "back",
        },
        {
            "type": "remote_pointer",
            "device_id": "pc-1",
            "timestamp": 1700000000010,
            "action": "tap",
            "target": "phone",
            "x": 0.5,
            "y": 0.5,
        },
        {
            "type": "device_quick_action",
            "device_id": "pc-1",
            "timestamp": 1700000000010,
            "action": "toggle_flashlight",
            "target": "phone",
        },
        {
            "type": "storage_list_request",
            "device_id": "pc-1",
            "timestamp": 1700000000010,
            "request_id": "req-1",
            "action": "list",
            "folder": "camera",
            "limit": 30,
        },
        {
            "type": "storage_list_response",
            "device_id": "phone-1",
            "timestamp": 1700000000010,
            "request_id": "req-1",
            "folder": "camera",
            "entries": [],
        },
        {
            "type": "trust_circle_sync",
            "device_id": "pc-1",
            "timestamp": 1700000000010,
            "circle_id": "circle-abcdef0123456789",
            "circle_pubkey": "K" * 44,
            "certificates": [],
            "crl_version": 1,
            "revoked_device_ids": [],
            "crl_signature": "S" * 88,
        },
        {
            "type": "audio_stream_control",
            "device_id": "pc-1",
            "timestamp": 1700000000010,
            "action": "start",
            "sample_rate": 48000,
            "channels": 2,
            "encoding": "pcm_s16le",
            "target": "phone",
        },
        {
            "type": "mic_stream_control",
            "device_id": "pc-1",
            "timestamp": 1700000000010,
            "action": "start",
            "sample_rate": 48000,
            "channels": 1,
            "encoding": "pcm_s16le",
        },
        {
            "type": "camera_stream_control",
            "device_id": "pc-1",
            "timestamp": 1700000000010,
            "action": "start",
            "width": 1280,
            "height": 720,
            "fps": 30,
            "facing": "back",
            "encoding": "mjpeg",
        },
        {
            "type": "display_stream_control",
            "device_id": "phone-1",
            "timestamp": 1700000000010,
            "action": "start",
            "fps": 12,
            "quality": 75,
        },
        {
            "type": "stream_open",
            "device_id": "phone-1",
            "timestamp": 1700000000010,
            "stream_kind": "camera_in",
            "width": 1280,
            "height": 720,
            "fps": 30,
        },
        {
            "type": "universal_control_state",
            "device_id": "pc-1",
            "timestamp": 1700000000010,
            "active": True,
            "edge": "right",
            "target": "phone",
            "cursor_x": 0.5,
            "cursor_y": 0.5,
        },
        {
            "type": "tv_voice_search",
            "device_id": "pc-1",
            "timestamp": 1700000000010,
            "action": "listen",
            "session_id": "vs-1",
            "language": "auto",
            "mic_source": "auto",
        },
        {
            "type": "tv_voice_search",
            "device_id": "phone-1",
            "timestamp": 1700000000011,
            "action": "submit",
            "session_id": "vs-1",
            "query": "عالم الحيوان",
            "mic_source": "phone",
            "rms_db": -18.5,
        },
        {
            "type": "tv_voice_search",
            "device_id": "pc-1",
            "timestamp": 1700000000012,
            "action": "transcribe_pcm",
            "session_id": "vs-2",
            "audio_pcm_b64": "AAAA",
            "sample_rate": 16000,
        },
        {
            "type": "launch_app",
            "device_id": "phone-1",
            "timestamp": 1700000000011,
            "package_name": "com.google.android.youtube.tv",
            "app_name": "YouTube",
        },
        {
            "type": "transfer_offer",
            "device_id": "phone-1",
            "timestamp": 1700000000012,
            "transfer_id": "tx-01",
            "name": "photo.jpg",
            "size": 1048576,
            "chunk_size": 262144,
            "direction": "upload",
        },
        {
            "type": "transfer_accept",
            "device_id": "pc-1",
            "timestamp": 1700000000013,
            "transfer_id": "tx-01",
            "offset": 0,
        },
        {
            "type": "transfer_reject",
            "device_id": "pc-1",
            "timestamp": 1700000000014,
            "transfer_id": "tx-01",
            "reason": "declined",
        },
        {
            "type": "transfer_open",
            "device_id": "phone-1",
            "timestamp": 1700000000015,
            "transfer_id": "tx-01",
            "direction": "upload",
            "offset": 0,
        },
        {
            "type": "transfer_progress",
            "device_id": "pc-1",
            "timestamp": 1700000000016,
            "transfer_id": "tx-01",
            "bytes_transferred": 262144,
            "total_bytes": 1048576,
        },
        {
            "type": "transfer_cancel",
            "device_id": "phone-1",
            "timestamp": 1700000000017,
            "transfer_id": "tx-01",
            "reason": "cancelled",
        },
        {
            "type": "transfer_done",
            "device_id": "phone-1",
            "timestamp": 1700000000018,
            "transfer_id": "tx-01",
            "total_bytes": 1048576,
            "sha256": "a" * 64,
        },
        {
            "type": "error",
            "device_id": "pc-1",
            "timestamp": 1700000000019,
            "code": "E_PROTOCOL_VERSION",
            "message": "Unsupported major version",
            "retryable": False,
            "supported_range": "1.0..1.1",
        },
        {"type": "ack", "device_id": "pc-1", "timestamp": 1700000000020, "ack_seq": 1, "status": "ok"},
        {
            "type": "theme_sync",
            "device_id": "phone-1",
            "timestamp": 1700000000021,
            "seed": 4287737380,
            "mode": "dark",
            "use_dynamic_color": False,
            "preset_id": "cyber_lime",
        },
        {
            "type": "desk_apps_request",
            "device_id": "phone-1",
            "timestamp": 1700000000022,
            "request_id": "apps-1",
            "include_icons": True,
            "limit": 80,
        },
        {
            "type": "desk_apps_response",
            "device_id": "pc-1",
            "timestamp": 1700000000023,
            "request_id": "apps-1",
            "apps": [{"desktop_id": "org.kde.dolphin.desktop", "name": "Dolphin"}],
        },
        {
            "type": "desk_app_launch",
            "device_id": "phone-1",
            "timestamp": 1700000000024,
            "desktop_id": "org.kde.dolphin.desktop",
            "focus_if_running": True,
        },
        {
            "type": "desk_capture",
            "device_id": "phone-1",
            "timestamp": 1700000000025,
            "action": "screenshot",
            "mode": "fullscreen",
            "copy_to_clipboard": True,
        },
        {
            "type": "desk_capture_result",
            "device_id": "pc-1",
            "timestamp": 1700000000026,
            "action": "screenshot",
            "ok": True,
            "recording": False,
            "saved_path": "/home/user/Pictures/Ecosystem/screenshot_1.png",
        },
        {
            "type": "desk_power",
            "device_id": "phone-1",
            "timestamp": 1700000000027,
            "action": "lock",
        },
        {
            "type": "desk_signature",
            "device_id": "phone-1",
            "timestamp": 1700000000028,
            "format": "png",
            "data_b64": "iVBORw0KGgo=",
            "mode": "paste",
        },
        {
            "type": "desk_input_heartbeat",
            "device_id": "phone-1",
            "timestamp": 1700000000029,
            "active": True,
            "release_all": False,
        },
    ]

    for msg in sample_messages:
        errs = validate_against_schema(msg, events_schema)
        if errs:
            print(f"FAIL [{msg['type']}]: {errs}")
            return 1
        print(f"  OK  {msg['type']}")

    print("All protocol schemas and sample wire messages validated successfully.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
