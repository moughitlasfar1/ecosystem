export type FileConsentMode = 'deny' | 'ask' | 'allow';

export interface PeerPermissions {
  input: boolean;
  clipboard: boolean;
  files: boolean;
  files_mode?: FileConsentMode;
  notifications?: boolean;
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
}

export interface AdbDeviceInfo {
  target: 'tv' | 'phone';
  serial: string;
  model: string;
  width: number;
  height: number;
}

export interface SharedFileEntry {
  name: string;
  size_bytes: number;
  modified_ms: number;
  path: string;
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
  pairing_open: boolean;
  pairing_remaining_secs: number;
  pairing_pin: string;
  pairing_uri: string;
  pending_pairs: PendingPairInfo[];
  paired_peers: PairedPeer[];
  recent_notifications: MirroredNotification[];
  active_transfers?: TransferSummary[];
  pending_transfers?: PendingTransferPrompt[];
}
