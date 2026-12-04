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
