// AUTO-GENERATED from /proto/events.json & /proto/error.json via `python3 tools/proto_gen.py --write`.
// Do not edit by hand.

export type EcosystemEventType =
  | "mouse_move" |
  | "mouse_click" |
  | "mouse_scroll" |
  | "text_input" |
  | "clipboard_sync" |
  | "key_action" |
  | "discovery_beacon" |
  | "auth_challenge" |
  | "key_exchange" |
  | "encrypted_frame" |
  | "auth_response" |
  | "auth_result" |
  | "pair_request" |
  | "pair_response" |
  | "cast_intent" |
  | "notification_mirror" |
  | "launch_app" |
  | "file_transfer" |
  | "transfer_offer" |
  | "transfer_accept" |
  | "transfer_reject" |
  | "transfer_open" |
  | "transfer_progress" |
  | "transfer_cancel" |
  | "transfer_done" |
  | "handoff_activity" |
  | "notification_action" |
  | "media_state" |
  | "media_control" |
  | "device_telemetry" |
  | "find_device" |
  | "camera_capture" |
  | "remote_pointer" |
  | "device_quick_action" |
  | "storage_list_request" |
  | "storage_list_response" |
  | "storage_mount_control" |
  | "storage_mount_status" |
  | "trust_circle_sync" |
  | "audio_stream_control" |
  | "mic_stream_control" |
  | "camera_stream_control" |
  | "display_stream_control" |
  | "stream_open" |
  | "universal_control_state" |
  | "tv_voice_search" |
  | "theme_sync" |
  | "desk_apps_request" |
  | "desk_apps_response" |
  | "desk_app_launch" |
  | "desk_capture" |
  | "desk_capture_result" |
  | "desk_power" |
  | "desk_signature" |
  | "desk_input_heartbeat" |
  | "error" |
  | "ack";

export const ECOSYSTEM_EVENT_TYPES: readonly EcosystemEventType[] = [
  "mouse_move",
  "mouse_click",
  "mouse_scroll",
  "text_input",
  "clipboard_sync",
  "key_action",
  "discovery_beacon",
  "auth_challenge",
  "key_exchange",
  "encrypted_frame",
  "auth_response",
  "auth_result",
  "pair_request",
  "pair_response",
  "cast_intent",
  "notification_mirror",
  "launch_app",
  "file_transfer",
  "transfer_offer",
  "transfer_accept",
  "transfer_reject",
  "transfer_open",
  "transfer_progress",
  "transfer_cancel",
  "transfer_done",
  "handoff_activity",
  "notification_action",
  "media_state",
  "media_control",
  "device_telemetry",
  "find_device",
  "camera_capture",
  "remote_pointer",
  "device_quick_action",
  "storage_list_request",
  "storage_list_response",
  "storage_mount_control",
  "storage_mount_status",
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
  "desk_apps_response",
  "desk_app_launch",
  "desk_capture",
  "desk_capture_result",
  "desk_power",
  "desk_signature",
  "desk_input_heartbeat",
  "error",
  "ack",
] as const;

export type EcosystemErrorCode =
  | "E_PROTOCOL_VERSION" |
  | "E_UNSUPPORTED_TYPE" |
  | "E_BAD_REQUEST" |
  | "E_FORBIDDEN" |
  | "E_BUSY" |
  | "E_TOO_LARGE";

export const ECOSYSTEM_ERROR_CODES: readonly EcosystemErrorCode[] = [
  "E_PROTOCOL_VERSION",
  "E_UNSUPPORTED_TYPE",
  "E_BAD_REQUEST",
  "E_FORBIDDEN",
  "E_BUSY",
  "E_TOO_LARGE",
] as const;

export const ECOSYSTEM_REQUIRED_FIELDS: Record<EcosystemEventType, readonly string[]> = {
  "mouse_move": ["dx", "dy"],
  "mouse_click": ["button", "state"],
  "mouse_scroll": ["dy"],
  "text_input": ["text"],
  "clipboard_sync": ["payload"],
  "key_action": ["key"],
  "discovery_beacon": ["device_name", "device_type", "ip", "port", "fingerprint"],
  "auth_challenge": ["nonce", "ephemeral_pubkey", "server_pubkey", "server_signature"],
  "key_exchange": ["ephemeral_pubkey", "client_nonce"],
  "encrypted_frame": ["counter", "ciphertext"],
  "auth_response": ["signature"],
  "auth_result": ["authenticated"],
  "pair_request": ["pin", "device_name", "device_type", "public_key", "signature"],
  "pair_response": ["accepted"],
  "cast_intent": ["url", "media_type", "action"],
  "notification_mirror": ["notification_id", "package_name", "app_name", "title", "body"],
  "launch_app": ["package_name"],
  "file_transfer": ["filename", "size_bytes"],
  "transfer_offer": ["transfer_id", "name", "size", "chunk_size"],
  "transfer_accept": ["transfer_id", "offset"],
  "transfer_reject": ["transfer_id", "reason"],
  "transfer_open": ["transfer_id", "direction", "offset"],
  "transfer_progress": ["transfer_id", "bytes_transferred", "total_bytes"],
  "transfer_cancel": ["transfer_id"],
  "transfer_done": ["transfer_id", "total_bytes", "sha256"],
  "handoff_activity": ["activity_type"],
  "notification_action": ["notification_id", "action"],
  "media_state": ["player", "status", "title"],
  "media_control": ["action"],
  "device_telemetry": ["device_type", "battery_pct", "charging"],
  "find_device": ["action", "target"],
  "camera_capture": ["action", "mode"],
  "remote_pointer": ["action", "target"],
  "device_quick_action": ["action", "target"],
  "storage_list_request": ["request_id", "folder"],
  "storage_list_response": ["request_id", "folder", "entries"],
  "storage_mount_control": ["action"],
  "storage_mount_status": ["active", "protocol"],
  "trust_circle_sync": ["circle_id", "circle_pubkey", "certificates", "crl_version", "revoked_device_ids", "crl_signature"],
  "audio_stream_control": ["action"],
  "mic_stream_control": ["action"],
  "camera_stream_control": ["action"],
  "display_stream_control": ["action"],
  "stream_open": ["stream_kind"],
  "universal_control_state": ["active"],
  "tv_voice_search": ["action"],
  "theme_sync": ["seed", "mode"],
  "desk_apps_request": ["request_id"],
  "desk_apps_response": ["request_id", "apps"],
  "desk_app_launch": ["desktop_id"],
  "desk_capture": ["action"],
  "desk_capture_result": ["action", "ok"],
  "desk_power": ["action"],
  "desk_signature": ["format", "data_b64"],
  "desk_input_heartbeat": ["active"],
  "error": ["code", "message"],
  "ack": ["ack_seq", "status"],
} as const;
