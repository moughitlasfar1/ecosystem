export type ViewMode = 'grid' | 'list' | 'folders' | 'recents';
export type ThemeMode = 'light' | 'graphite' | 'midnight' | 'pure-black';
export type AccentId = 'indigo' | 'teal' | 'coral' | 'sage' | 'amber' | 'violet';

export interface ToolbarConfig {
  show_search: boolean;
  show_view_switcher: boolean;
  show_favorites_filter: boolean;
  show_duplicates: boolean;
  show_refresh: boolean;
  show_upload_status: boolean;
}

export interface GalleryConfig {
  root_folders: string[];
  phone_recents_folders: string[];
  upload_watch_folders: string[];
  theme_mode: ThemeMode;
  accent_id: AccentId;
  thumbnail_size: 'normal' | 'large';
  grid_cell_px: number;
  toolbar: ToolbarConfig;
  google_client_id: string;
  google_client_secret: string;
  google_upload_paused: boolean;
  sync_theme_with_pc: boolean;
}

export interface MediaItem {
  path: string;
  name: string;
  folder: string;
  ext: string;
  size_bytes: number;
  width: number;
  height: number;
  modified_at: number;
  is_favorite: boolean;
  is_phone_recent: boolean;
}

export interface FolderSummary {
  path: string;
  name: string;
  count: number;
  cover_path: string | null;
  latest_modified_at: number;
}

export interface ScanResult {
  items: MediaItem[];
  folders: FolderSummary[];
  phone_recents_count: number;
}

export interface DuplicateItem {
  path: string;
  name: string;
  folder: string;
  size_bytes: number;
  width: number;
  height: number;
  modified_at: number;
  is_best: boolean;
}

export interface DuplicateGroup {
  group_id: string;
  kind: 'exact' | 'similar';
  reclaimable_bytes: number;
  items: DuplicateItem[];
}

export interface UploadStatus {
  signed_in: boolean;
  active: boolean;
  paused: boolean;
  queue_count: number;
  uploaded_count: number;
  last_synced_at: number | null;
  last_error: string | null;
}

export interface TrashResult {
  trashed: string[];
  errors: string[];
}

function thumbOrigin(): string {
  const isWindows =
    typeof navigator !== 'undefined' && /windows/i.test(navigator.userAgent);
  return isWindows ? 'http://thumb.localhost' : 'thumb://localhost';
}

export function thumbUrl(path: string, tier: 'normal' | 'large' = 'large'): string {
  return `${thumbOrigin()}/?path=${encodeURIComponent(path)}&tier=${tier}`;
}

export function fullImageUrl(path: string): string {
  return `${thumbOrigin()}/?path=${encodeURIComponent(path)}&full=1`;
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const kb = bytes / 1024;
  if (kb < 1024) return `${kb.toFixed(1)} KB`;
  const mb = kb / 1024;
  if (mb < 1024) return `${mb.toFixed(1)} MB`;
  return `${(mb / 1024).toFixed(2)} GB`;
}

export function formatDate(epochSecs: number): string {
  if (!epochSecs) return '—';
  return new Date(epochSecs * 1000).toLocaleString(undefined, {
    month: 'short',
    day: 'numeric',
    year: 'numeric',
    hour: '2-digit',
    minute: '2-digit',
  });
}
