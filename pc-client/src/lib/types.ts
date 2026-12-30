export type FileConsentMode = 'deny' | 'ask' | 'allow';

export interface PeerPermissions {
  input: boolean;
  clipboard: boolean;
  files: boolean;
  files_mode?: FileConsentMode;
  notifications?: boolean;
  screen?: boolean;
  camera?: boolean;
  mic?: boolean;
  audio?: boolean;
  storage?: boolean;
  quick_actions?: boolean;
}

export interface PairedPeer {
  device_id: string;
  device_name: string;
  device_type: 'pc' | 'phone' | 'tv';
  public_key: string;
  fingerprint: string;
  paired_at: number;
  permissions: PeerPermissions;
  app_version?: string;
}

export interface PendingPairInfo {
  device_id: string;
  device_name: string;
  device_type: 'pc' | 'phone' | 'tv';
  fingerprint: string;
  auth_code?: string;
  requested_at: number;
  default_permissions: PeerPermissions;
}

export interface TransferSummary {
  transfer_id: string;
  peer_device_id: string;
  name: string;
  direction: 'upload' | 'download' | string;
  size: number;
  bytes_transferred: number;
  state: 'pendingconsent' | 'accepted' | 'active' | 'completed' | 'cancelled' | 'rejected' | string;
  saved_path?: string;
}

export interface PendingTransferPrompt {
  transfer_id: string;
  peer_device_id: string;
  name: string;
  size: number;
  chunk_size: number;
}

export interface MirroredNotification {
  notification_id: string;
  device_id: string;
  package_name: string;
  app_name: string;
  title: string;
  body: string;
  category: string;
  timestamp: number;
  can_reply?: boolean;
  reply_label?: string;
}

export interface HandoffItem {
  device_id: string;
  activity_type: 'url' | 'text' | string;
  url?: string;
  title?: string;
  text?: string;
  position_ms?: number | null;
  timestamp: number;
}

export interface ClipboardHistorySummary {
  id: string;
  mime_type: string;
  preview: string;
  is_url: boolean;
  timestamp: number;
  pinned: boolean;
  source: string;
  text_payload?: string | null;
}

export interface GuestRemoteStatus {
  active: boolean;
  token: string;
  url: string;
  remaining_secs: number;
  approved: boolean;
  pending_approval: boolean;
  pending_ip?: string | null;
  client_ip?: string | null;
  guest_name: string;
  events_count: number;
}

export interface MediaStateInfo {
  target?: string;
  player: string;
  package_name?: string | null;
  status: 'playing' | 'paused' | 'stopped' | string;
  title: string;
  artist?: string;
  album?: string;
  volume?: number;
  volume_index?: number | null;
  volume_max?: number | null;
  muted?: boolean;
  position_ms?: number | null;
  duration_ms?: number | null;
  can_seek?: boolean | null;
  url?: string | null;
  can_next: boolean;
  can_prev: boolean;
}

export interface AudioSinkStatus {
  active: boolean;
  sink_name: string;
  target?: string | null;
  sample_rate: number;
  channels: number;
}

export interface CameraStatus {
  active: boolean;
  facing: string;
  width?: number;
  height?: number;
  target_fps?: number;
  fps_actual?: number;
  encoding?: string;
  rotation?: number;
  mirror?: boolean;
  v4l2_device?: string | null;
  v4l2_card_label?: string | null;
  v4l2_ready: boolean;
  v4l2_exclusive_caps?: boolean;
  v4l2_module_installed?: boolean;
  pipewire_camera_visible?: boolean;
  ffmpeg_available?: boolean;
  ffplay_available?: boolean;
  preview_running?: boolean;
  lan_port_reachable?: boolean;
  stream_state?: 'off' | 'waiting_for_phone' | 'receiving' | 'error' | string;
  last_error?: string | null;
  setup_hint?: string | null;
  persist_hint?: string | null;
  frames_received: number;
}

export interface MicStatus {
  active: boolean;
  muted?: boolean;
  state?: 'off' | 'waiting_for_phone' | 'streaming' | 'muted' | 'error' | string;
  source_name: string;
  source_label?: string;
  source_visible?: boolean;
  level_pct?: number;
  sample_rate: number;
  channels: number;
  chunks_received: number;
  last_error?: string | null;
}

export interface DisplayStreamStatus {
  active: boolean;
  fps: number;
  quality: number;
  backend?: string;
  codec?: string;
  hw_encoder?: string | null;
}

export interface PhoneStorageEntry {
  name: string;
  rel_path: string;
  size_bytes: number;
  modified_ms: number;
  mime_type?: string;
}

export interface PhoneStorageSnapshot {
  request_id: string;
  folder: string;
  entries: PhoneStorageEntry[];
  error?: string | null;
  updated_at: number;
}

export interface UpdateCheckResult {
  current_version: string;
  latest_version: string;
  update_available: boolean;
  release_url: string;
}

export interface DoctorCheck {
  id: string;
  name: string;
  category: string;
  status: 'ok' | 'warn' | 'missing' | string;
  detail: string;
  fix_command?: string | null;
}

export interface DoctorReport {
  healthy_count: number;
  total_count: number;
  checks: DoctorCheck[];
}

export interface DeviceCertificate {
  circle_id: string;
  circle_pubkey: string;
  device_id: string;
  device_name: string;
  device_type: string;
  device_pubkey: string;
  issued_at: number;
  expires_at: number;
  serial: number;
  signature: string;
}

export interface TrustCircleStatus {
  circle_id: string;
  circle_pubkey: string;
  member_count: number;
  revoked_count: number;
  crl_version: number;
  members: DeviceCertificate[];
}

export interface TrustCircleBackupResult {
  path: string;
  bundle_json: string;
  circle_id: string;
  crl_version: number;
}

export interface DeviceTelemetryInfo {
  device_id: string;
  device_type: 'pc' | 'phone' | 'tv' | string;
  battery_pct: number;
  charging: boolean;
  wifi_rssi?: number | null;
  wifi_ssid?: string | null;
  storage_free_mb?: number | null;
  updated_at: number;
}

export interface UniversalControlInfo {
  active: boolean;
  target: string;
  edge: string;
  cursor_x: number;
  cursor_y: number;
}

export interface AdbDeviceInfo {
  target: 'tv' | 'phone';
  serial: string;
  model: string;
  width: number;
  height: number;
}

export interface TvVoiceStatus {
  state: 'idle' | 'listening' | 'transcribing' | 'searching' | 'error' | string;
  mic_mode: 'auto' | 'phone' | 'pc' | string;
  active_mic?: string | null;
  auto_detect_tv: boolean;
  pc_mic_consent: boolean;
  pc_mic_recording: boolean;
  language: string;
  session_id?: string | null;
  partial_transcript: string;
  last_query?: string | null;
  last_error?: string | null;
  pc_rms_db?: number | null;
  phone_rms_db?: number | null;
  pc_mic_available: boolean;
  local_stt_engine?: string | null;
}

export interface SessionGrantsSnapshot {
  screen_device_id?: string | null;
  camera_device_id?: string | null;
  mic_device_id?: string | null;
  audio_device_id?: string | null;
  storage_device_id?: string | null;
}

export interface SharedFileEntry {
  name: string;
  size_bytes: number;
  modified_ms: number;
  path: string;
}

export interface ThemeSyncState {
  seed: number;
  mode: 'light' | 'dark' | 'system' | string;
  use_dynamic_color?: boolean | null;
  preset_id?: string | null;
  updated_at: number;
  source_device_id: string;
}

export interface HubStatus {
  device_id: string;
  device_name: string;
  app_version?: string;
  ip: string;
  ws_port: number;
  media_port: number;
  display_backend: string;
  input_ready: boolean;
  fingerprint: string;
  keyring_backend?: string;
  autostart_enabled?: boolean;
  pairing_open: boolean;
  pairing_remaining_secs: number;
  pairing_pin: string;
  pairing_uri: string;
  pending_pairs: PendingPairInfo[];
  paired_peers: PairedPeer[];
  trust_circle?: TrustCircleStatus;
  peer_telemetry?: DeviceTelemetryInfo[];
  phone_storage?: PhoneStorageSnapshot | null;
  last_capture_path?: string | null;
  recent_notifications: MirroredNotification[];
  recent_handoffs?: HandoffItem[];
  clipboard_history?: ClipboardHistorySummary[];
  guest_remote?: GuestRemoteStatus;
  current_media?: MediaStateInfo | null;
  tv_media?: MediaStateInfo | null;
  phone_media?: MediaStateInfo | null;
  tv_voice?: TvVoiceStatus;
  audio_sink?: AudioSinkStatus;
  camera?: CameraStatus;
  mic?: MicStatus;
  display_stream?: DisplayStreamStatus;
  universal_control?: UniversalControlInfo;
  session_grants?: SessionGrantsSnapshot;
  connected_peer_ids?: string[];
  active_transfers?: TransferSummary[];
  pending_transfers?: PendingTransferPrompt[];
  theme_state?: ThemeSyncState | null;
}

export type DynamicLockMode = 'bluetooth' | 'lan_heartbeat' | 'hybrid';

export interface DynamicLockConfig {
  enabled: boolean;
  target_mac: string | null;
  rssi_threshold_dbm: number;
  grace_period_secs: number;
  detection_mode: DynamicLockMode;
}

export interface BtPairedDevice {
  mac: string;
  name: string;
  connected: boolean;
  rssi_dbm?: number | null;
}

export interface DynamicLockStatus {
  enabled: boolean;
  detection_mode: DynamicLockMode;
  target_mac: string | null;
  target_name?: string | null;
  state: 'disabled' | 'no_target' | 'waiting_for_device' | 'armed' | 'countdown' | 'locked' | 'unsupported' | string;
  connected: boolean;
  rssi_dbm?: number | null;
  lan_alive: boolean;
  lan_peer_name?: string | null;
  bt_service_active: boolean;
  bt_adapter_powered: boolean;
  bt_paired: boolean;
  bt_trusted: boolean;
  bt_seen: boolean;
  last_seen_ms?: number | null;
  diagnostic_note: string;
  rssi_threshold_dbm: number;
  grace_period_secs: number;
  grace_remaining_secs?: number | null;
  last_locked_at_ms?: number | null;
  bt_available: boolean;
  detail: string;
}

export interface PhoneMountStatus {
  phone_sharing: boolean;
  mounted: boolean;
  backend: 'dolphin_kio' | 'rclone_fuse' | 'none' | string;
  protocol: string;
  endpoint_display?: string | null;
  mount_point?: string | null;
  roots: string[];
  all_files_granted?: boolean | null;
  dolphin_available: boolean;
  kioclient_available: boolean;
  rclone_available: boolean;
  error?: string | null;
  detail: string;
}
