export interface PairedPeer {
  device_id: string;
  device_name: string;
  device_type: 'pc' | 'phone' | 'tv';
  public_key: string;
  paired_at: number;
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
  ip: string;
  ws_port: number;
  media_port: number;
  display_backend: string;
  input_ready: boolean;
  fingerprint: string;
  pairing_pin: string;
  pairing_uri: string;
  paired_peers: PairedPeer[];
  recent_notifications: MirroredNotification[];
}
