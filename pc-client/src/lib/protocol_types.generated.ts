// AUTO-GENERATED from /proto/events.json via `python3 tools/proto_gen.py --write`.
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
  "ack",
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
  "ack": ["ack_seq", "status"],
} as const;
