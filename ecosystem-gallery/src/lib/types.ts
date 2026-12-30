export type ViewMode = 'grid' | 'list' | 'folders';
export type TimeBucket = 'years' | 'months' | 'days' | 'all';
export type MediaKind = 'image' | 'video';
export type MediaFilter = 'all' | 'images' | 'videos' | 'favorites';
export type SortOrder = 'newest' | 'oldest' | 'name_asc' | 'name_desc' | 'size_desc';
export type VideoPlayerPref = 'mpv' | 'vlc' | 'system';
export type ClipboardCopyMode = 'smart' | 'image' | 'uri';

export type SidebarSection =
  | 'library'
  | 'pixel'
  | 'favorites'
  | 'recents'
  | 'videos'
  | 'screenshots'
  | 'animated'
  | 'folder'
  | 'drive'
  | 'duplicates';

export type ThemeMode =
  | 'system'
  | 'light'
  | 'dark'
  | 'midnight'
  | 'graphite'
  | 'oled-black'
  | 'mocha'
  | 'forest'
  | 'aubergine'
  | 'arctic-night'
  | 'ocean'
  | 'crimson'
  | 'slate'
  | 'espresso';

export type AccentId =
  | 'auto'
  | 'cobalt'
  | 'royal-violet'
  | 'coral-red'
  | 'sunset-orange'
  | 'amber-gold'
  | 'emerald-green'
  | 'teal'
  | 'magenta'
  | 'slate'
  | 'sky-blue'
  | 'lavender'
  | 'lime-green'
  | 'rose'
  | 'tangy-orange'
  | 'ochre'
  | 'deep-teal'
  | 'berry'
  | (string & {});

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
  match_system_theme: boolean;
  accent_id: AccentId;
  default_view: ViewMode;
  sort_order: SortOrder;
  recursive_scan: boolean;
  show_hidden_files: boolean;
  thumbnail_size: 'normal' | 'large';
  grid_cell_px: number;
  video_autoplay: boolean;
  video_mute_default: boolean;
  video_loop: boolean;
  generate_video_thumbnails: boolean;
  auto_open_heavy_videos_in_mpv: boolean;
  preferred_video_player: VideoPlayerPref;
  clipboard_copy_mode: ClipboardCopyMode;
  thumb_cache_limit_mb: number;
  max_workers: number;
  show_memory_strip: boolean;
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
  kind: MediaKind;
  size_bytes: number;
  width: number;
  height: number;
  duration_secs: number | null;
  video_codec: string | null;
  modified_at: number;
  is_favorite: boolean;
  is_phone_recent: boolean;
  is_screenshot: boolean;
  is_animated: boolean;
}

export interface VideoMetadata {
  path: string;
  duration_secs: number | null;
  width: number;
  height: number;
  codec: string | null;
}

export interface CopyResult {
  mode: 'image' | 'uri';
  label: string;
}

export interface ThumbCacheStats {
  total_bytes: number;
  file_count: number;
  cache_dir: string;
}

export interface EcosystemStatus {
  gallery_socket_path: string;
  gallery_socket_active: boolean;
  pc_hub_socket_path: string;
  pc_hub_connected: boolean;
}

export interface MemoryHighlight {
  id: string;
  title: string;
  subtitle: string;
  count: number;
  cover_path: string | null;
  paths: string[];
}

export interface PixelDropPayload {
  path: string;
  name: string;
  kind: MediaKind;
}

export interface PixelSyncResult {
  online: boolean;
  items: MediaItem[];
  cached_count: number;
  detail: string;
}

export function isPixelPath(path: string): boolean {
  return path.startsWith('pixel://');
}

export type CropPreset = 'free' | '1:1' | '16:9' | '9:16';

export interface EditParams {
  path: string;
  crop_preset: CropPreset;
  crop_x?: number;
  crop_y?: number;
  crop_w?: number;
  crop_h?: number;
  rotate_deg: number;
  flip_h: boolean;
  flip_v: boolean;
  strip_exif: boolean;
}

export interface EditEstimate {
  orig_width: number;
  orig_height: number;
  orig_bytes: number;
  new_width: number;
  new_height: number;
  est_bytes: number;
}

export interface EditSaveResult {
  saved_path: string;
  width: number;
  height: number;
  size_bytes: number;
}

export interface FolderSummary {
  path: string;
  name: string;
  count: number;
  cover_path: string | null;
  latest_modified_at: number;
}

export interface DriveInfo {
  name: string;
  mount_path: string;
  free_bytes: number;
  free_label: string;
}

export interface ScanResult {
  items: MediaItem[];
  folders: FolderSummary[];
  phone_recents_count: number;
  videos_count: number;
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

let mediaServerBase: string | null = null;

export function setMediaServerBase(url: string): void {
  mediaServerBase = url;
}

export function thumbUrl(path: string, tier: 'normal' | 'large' = 'large'): string {
  return `${thumbOrigin()}/?path=${encodeURIComponent(path)}&tier=${tier}`;
}

export function fullImageUrl(path: string): string {
  return `${thumbOrigin()}/?path=${encodeURIComponent(path)}&full=1`;
}

export function mediaUrl(path: string): string {
  if (!mediaServerBase) return '';
  return `${mediaServerBase}&path=${encodeURIComponent(path)}`;
}

export function isHeavyVideo(item: MediaItem): boolean {
  if (item.kind !== 'video') return false;
  const codec = (item.video_codec ?? '').toLowerCase();
  if (
    codec === 'av1' ||
    codec === 'hevc' ||
    codec === 'h265' ||
    codec === 'hev1' ||
    codec === 'hvc1'
  ) {
    return true;
  }
  const maxDim = Math.max(item.width || 0, item.height || 0);
  const minDim = Math.min(item.width || 0, item.height || 0);
  return maxDim > 1920 || minDim > 1080;
}

export function formatDuration(secs: number | null | undefined): string {
  if (secs == null || !Number.isFinite(secs) || secs < 0) return '';
  const total = Math.floor(secs);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  if (h > 0) return `${h}:${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}`;
  return `${m}:${String(s).padStart(2, '0')}`;
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const kb = bytes / 1024;
  if (kb < 1024) return `${kb.toFixed(1)} KB`;
  const mb = kb / 1024;
  if (mb < 1024) return `${mb.toFixed(1)} MB`;
  return `${(mb / 1024).toFixed(2)} GB`;
}

export function formatShortDate(epochSecs: number): string {
  if (!epochSecs) return '—';
  return new Date(epochSecs * 1000).toLocaleDateString(undefined, {
    day: 'numeric',
    month: 'short',
    year: 'numeric',
  });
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

export function formatLightboxDate(epochSecs: number): { date: string; time: string } {
  if (!epochSecs) return { date: '', time: '' };
  const d = new Date(epochSecs * 1000);
  return {
    date: d.toLocaleDateString(undefined, {
      weekday: 'long',
      day: 'numeric',
      month: 'long',
      year: 'numeric',
    }),
    time: d.toLocaleTimeString(undefined, {
      hour: '2-digit',
      minute: '2-digit',
      hour12: false,
    }),
  };
}

export function folderBaseName(path: string): string {
  const cleaned = path.replace(/\/+$/, '');
  const parts = cleaned.split('/');
  return parts[parts.length - 1] || path;
}
