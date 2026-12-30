<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { applyTheme, findTheme } from './lib/theme';
  import { matchesFolderSearch, matchesMediaSearch } from './lib/search';
  import {
    folderBaseName,
    setMediaServerBase,
    type AccentId,
    type ClipboardCopyMode,
    type CopyResult,
    type DriveInfo,
    type DuplicateGroup,
    type FolderSummary,
    type GalleryConfig,
    type MediaFilter,
    type MediaItem,
    type MemoryHighlight,
    type PixelDropPayload,
    type PixelSyncResult,
    type ScanResult,
    type SidebarSection,
    type ThemeMode,
    type TimeBucket,
    type TrashResult,
    type UploadStatus,
    type VideoMetadata,
    type ViewMode,
  } from './lib/types';
  import GridView from './components/GridView.svelte';
  import ListView from './components/ListView.svelte';
  import FoldersView from './components/FoldersView.svelte';
  import DuplicatesView from './components/DuplicatesView.svelte';
  import Lightbox from './components/Lightbox.svelte';
  import SettingsModal from './components/SettingsModal.svelte';
  import CommandPalette from './components/CommandPalette.svelte';
  import CompareView from './components/CompareView.svelte';
  import MemoryStrip from './components/MemoryStrip.svelte';
  import TvSlideshowBar from './components/TvSlideshowBar.svelte';

  interface NavEntry {
    section: SidebarSection;
    view: ViewMode;
    folder: string | null;
    drivePath: string | null;
  }

  let config = $state<GalleryConfig | null>(null);
  let libraryItems = $state<MediaItem[]>([]);
  let pixelItems = $state<MediaItem[]>([]);
  let pixelOnline = $state(false);
  let pixelDetail = $state('Pixel offline — connect Pixel in Ecosystem Hub');
  let pixelLoading = $state(false);
  let pixelLoaded = $state(false);
  let driveItems = $state<MediaItem[]>([]);
  let folders = $state<FolderSummary[]>([]);
  let drives = $state<DriveInfo[]>([]);
  let phoneRecentsCount = $state(0);
  let videosCount = $state(0);
  let loading = $state(false);
  let search = $state('');
  let searchInputEl = $state<HTMLInputElement | null>(null);

  let section = $state<SidebarSection>('library');
  let view = $state<ViewMode>('grid');
  let mediaFilter = $state<MediaFilter>('all');
  let timeBucket = $state<TimeBucket>('all');
  let activeFolder = $state<string | null>(null);
  let activeDrivePath = $state<string | null>(null);
  let history = $state<NavEntry[]>([{ section: 'library', view: 'grid', folder: null, drivePath: null }]);
  let historyIdx = $state(0);

  let selectedIndex = $state(-1);
  let selectedPaths = $state<Set<string>>(new Set());
  let lightboxIndex = $state<number | null>(null);
  let showSettings = $state(false);
  let showCommandPalette = $state(false);
  let showCompare = $state(false);
  let scanningDuplicates = $state(false);
  let includePerceptual = $state(false);
  let duplicateGroups = $state<DuplicateGroup[]>([]);
  let canUndoTrash = $state(false);
  let uploadStatus = $state<UploadStatus | null>(null);
  let autoAccentHex = $state<string | null>(null);
  let cacheBust = $state(0);
  let memoryHighlights = $state<MemoryHighlight[]>([]);
  let activeMemory = $state<MemoryHighlight | null>(null);
  let memoryDismissed = $state(false);
  let pixelDrop = $state<PixelDropPayload | null>(null);
  let pixelDropTimer: ReturnType<typeof setTimeout> | null = null;
  let tvSlideshowActive = $state(false);
  let tvSlideshowPlaying = $state(true);
  let tvSlideshowIdx = $state(0);
  let tvSlideshowInterval = $state<5 | 10 | 30>(10);
  let tvSlideshowPaths = $state<string[]>([]);
  let toast = $state('');
  let toastTimer: ReturnType<typeof setTimeout> | null = null;
  const probedVideos = new Set<string>();
  let libraryReqId = 0;
  let driveReqId = 0;

  function seedToHex(seed?: number | null): string | null {
    if (typeof seed !== 'number' || !Number.isFinite(seed)) return null;
    const rgb = (seed >>> 0) & 0xffffff;
    return `#${rgb.toString(16).padStart(6, '0')}`;
  }

  function showToast(msg: string, durationMs = 3200) {
    toast = msg;
    if (toastTimer) clearTimeout(toastTimer);
    toastTimer = setTimeout(() => (toast = ''), durationMs);
  }

  let activeItems = $derived(
    section === 'pixel'
      ? pixelItems
      : section === 'drive'
        ? driveItems
        : libraryItems,
  );

  let activeMemorySet = $derived(activeMemory ? new Set(activeMemory.paths) : null);

  let filteredItems = $derived.by(() => {
    const nowSecs = Math.floor(Date.now() / 1000);
    const list = activeItems.filter((item) => {
      if (activeMemorySet && !activeMemorySet.has(item.path)) return false;
      if (section === 'favorites' && !item.is_favorite) return false;
      if (section === 'recents' && !item.is_phone_recent) return false;
      if (section === 'videos' && item.kind !== 'video') return false;
      if (section === 'screenshots' && !item.is_screenshot) return false;
      if (section === 'animated' && !item.is_animated) return false;
      if (section === 'folder' && activeFolder) {
        const prefix = activeFolder.endsWith('/') ? activeFolder : `${activeFolder}/`;
        if (item.path !== activeFolder && !item.path.startsWith(prefix)) return false;
      }
      if (mediaFilter === 'images' && item.kind !== 'image') return false;
      if (mediaFilter === 'videos' && item.kind !== 'video') return false;
      if (mediaFilter === 'favorites' && !item.is_favorite) return false;
      if (search.trim() && !matchesMediaSearch(item, search, nowSecs)) return false;
      return true;
    });
    const order = config?.sort_order ?? 'newest';
    return list.toSorted((a, b) => {
      if (order === 'oldest') return a.modified_at - b.modified_at || a.name.localeCompare(b.name);
      if (order === 'name_asc') return a.name.localeCompare(b.name);
      if (order === 'name_desc') return b.name.localeCompare(a.name);
      if (order === 'size_desc') return b.size_bytes - a.size_bytes || a.name.localeCompare(b.name);
      return b.modified_at - a.modified_at || a.name.localeCompare(b.name);
    });
  });

  let filteredFolders = $derived.by(() => {
    const q = search.trim();
    if (!q) return folders;
    const matchedDirs = new Set(filteredItems.map((i) => i.folder));
    return folders.filter((f) => matchesFolderSearch(f, q) || matchedDirs.has(f.path));
  });

  let compareItems = $derived.by(() => {
    const paths = Array.from(selectedPaths);
    const byPath = new Map(activeItems.map((i) => [i.path, i]));
    return paths.map((p) => byPath.get(p)).filter((x): x is MediaItem => !!x);
  });

  $effect(() => {
    if (selectedIndex >= filteredItems.length) {
      selectedIndex = filteredItems.length > 0 ? filteredItems.length - 1 : -1;
    }
    if (lightboxIndex !== null && lightboxIndex >= filteredItems.length) {
      lightboxIndex = filteredItems.length > 0 ? filteredItems.length - 1 : null;
    }
  });

  let scrollResetKey = $derived(
    `${section}|${activeFolder ?? ''}|${activeDrivePath ?? ''}|${mediaFilter}|${timeBucket}|${activeMemory?.id ?? ''}|${search.trim()}`,
  );

  let pageTitle = $derived.by(() => {
    if (activeMemory) return activeMemory.title;
    if (section === 'library') return 'Library';
    if (section === 'pixel') return 'Pixel';
    if (section === 'favorites') return 'Favorites';
    if (section === 'recents') return 'Recents';
    if (section === 'videos') return 'Videos';
    if (section === 'screenshots') return 'Screenshots';
    if (section === 'animated') return 'Animated';
    if (section === 'duplicates') return 'Duplicates';
    if (section === 'folder' && activeFolder) return folderBaseName(activeFolder);
    if (section === 'drive' && activeDrivePath) {
      return drives.find((d) => d.mount_path === activeDrivePath)?.name ?? activeDrivePath;
    }
    return 'Library';
  });

  function pushNav(entry: NavEntry) {
    section = entry.section;
    view = entry.view;
    activeFolder = entry.folder;
    activeDrivePath = entry.drivePath;
    activeMemory = null;
    selectedIndex = -1;
    const sliced = history.slice(0, historyIdx + 1);
    sliced.push(entry);
    history = sliced;
    historyIdx = sliced.length - 1;
  }

  function openSection(next: SidebarSection, folder: string | null = null, drivePath: string | null = null) {
    pushNav({ section: next, view, folder, drivePath });
    if (next === 'duplicates') {
      runDuplicateScan();
    } else if (next === 'pixel') {
      void refreshPixelMedia();
    } else if (next === 'drive' && drivePath) {
      loadDrive(drivePath);
    }
  }

  function goBack() {
    if (historyIdx <= 0) return;
    historyIdx -= 1;
    const e = history[historyIdx];
    section = e.section;
    view = e.view;
    activeFolder = e.folder;
    activeDrivePath = e.drivePath;
    activeMemory = null;
    selectedIndex = -1;
    if (e.section === 'duplicates') runDuplicateScan();
    else if (e.section === 'drive' && e.drivePath) loadDrive(e.drivePath);
  }

  function goForward() {
    if (historyIdx >= history.length - 1) return;
    historyIdx += 1;
    const e = history[historyIdx];
    section = e.section;
    view = e.view;
    activeFolder = e.folder;
    activeDrivePath = e.drivePath;
    activeMemory = null;
    selectedIndex = -1;
    if (e.section === 'duplicates') runDuplicateScan();
    else if (e.section === 'drive' && e.drivePath) loadDrive(e.drivePath);
  }

  async function refreshPixelMedia() {
    pixelLoading = true;
    try {
      const res = await invoke<PixelSyncResult>('sync_pixel_media');
      pixelItems = res.items;
      pixelOnline = res.online;
      pixelDetail = res.detail;
      pixelLoaded = true;
    } catch (err) {
      pixelOnline = false;
      pixelDetail = 'Pixel offline — showing cached thumbnails';
      showToast(`Pixel sync error: ${err}`, 5000);
    } finally {
      pixelLoading = false;
    }
  }

  async function savePixelToPc(path: string) {
    try {
      const savedPath = await invoke<string>('save_pixel_media_to_pc', { path });
      const file = savedPath.split('/').pop() ?? savedPath;
      showToast(`Saved to Pictures/Ecosystem/Pixel/${file}`);
      void refreshLibrary();
    } catch (err) {
      showToast(`Save error: ${err}`, 5000);
    }
  }

  async function refreshLibrary() {
    const myReq = ++libraryReqId;
    loading = true;
    try {
      const [res, drv] = await Promise.all([
        invoke<ScanResult>('scan_library'),
        invoke<DriveInfo[]>('list_mounted_drives'),
      ]);
      if (myReq !== libraryReqId) return;
      libraryItems = res.items;
      folders = res.folders;
      phoneRecentsCount = res.phone_recents_count;
      videosCount = res.videos_count;
      drives = drv;
      invoke<MemoryHighlight[]>('get_memory_highlights')
        .then((m) => {
          if (myReq === libraryReqId) memoryHighlights = m;
        })
        .catch(() => {});
    } catch (err) {
      if (myReq === libraryReqId) showToast(`Scan error: ${err}`, 5000);
    } finally {
      if (myReq === libraryReqId) loading = false;
    }
  }

  async function loadDrive(path: string) {
    const myReq = ++driveReqId;
    loading = true;
    try {
      const res = await invoke<ScanResult>('scan_folder_on_demand', { path });
      if (myReq !== driveReqId) return;
      driveItems = res.items;
    } catch (err) {
      if (myReq === driveReqId) showToast(`Drive scan error: ${err}`, 5000);
    } finally {
      if (myReq === driveReqId) loading = false;
    }
  }

  async function refreshUploadStatus() {
    try {
      uploadStatus = await invoke<UploadStatus>('get_upload_status');
    } catch {}
  }

  async function addWatchedFolder() {
    try {
      const picked = await invoke<string | null>('pick_folder');
      if (!picked || !config) return;
      if (!config.root_folders.includes(picked)) {
        await saveSettings({ ...$state.snapshot(config), root_folders: [...config.root_folders, picked] });
      }
    } catch (err) {
      showToast(`Folder picker error: ${err}`, 5000);
    }
  }

  function toggleSelectPath(path: string) {
    const next = new Set(selectedPaths);
    if (next.has(path)) {
      next.delete(path);
    } else if (next.size < 4) {
      next.add(path);
    } else {
      showToast('Select up to 4 items for side-by-side Compare');
      return;
    }
    selectedPaths = next;
  }

  function openCompare() {
    if (compareItems.length < 2) {
      showToast('Select 2–4 items (checkbox or Ctrl+Click) to Compare');
      return;
    }
    showCompare = true;
  }

  function showPixelDropToast(payload: PixelDropPayload) {
    pixelDrop = payload;
    if (pixelDropTimer) clearTimeout(pixelDropTimer);
    pixelDropTimer = setTimeout(() => (pixelDrop = null), 8000);
  }

  async function castSlideAt(idx: number) {
    const path = tvSlideshowPaths[idx];
    if (!path) return false;
    try {
      await invoke<string>('cast_to_tv', { path });
      return true;
    } catch (err) {
      tvSlideshowActive = false;
      tvSlideshowPlaying = false;
      showToast(`TV slideshow stopped: ${err}`, 6500);
      return false;
    }
  }

  async function startTvSlideshow() {
    const sourcePaths =
      selectedPaths.size >= 2
        ? Array.from(selectedPaths)
        : filteredItems.filter((i) => i.kind === 'image').map((i) => i.path);
    if (sourcePaths.length === 0) {
      showToast('No images available for TV Slideshow');
      return;
    }
    tvSlideshowPaths = sourcePaths;
    tvSlideshowIdx = 0;
    const ok = await castSlideAt(0);
    if (ok) {
      tvSlideshowActive = true;
      tvSlideshowPlaying = true;
      showToast(`TV Slideshow started (${sourcePaths.length} photos)`);
    }
  }

  $effect(() => {
    if (!tvSlideshowActive || !tvSlideshowPlaying || tvSlideshowPaths.length <= 1) return;
    const timer = setInterval(() => {
      const next = (tvSlideshowIdx + 1) % tvSlideshowPaths.length;
      tvSlideshowIdx = next;
      void castSlideAt(next);
    }, tvSlideshowInterval * 1000);
    return () => clearInterval(timer);
  });

  async function toggleFavorite(path: string) {
    try {
      const fav = await invoke<boolean>('toggle_favorite', { path });
      libraryItems = libraryItems.map((i) => (i.path === path ? { ...i, is_favorite: fav } : i));
      driveItems = driveItems.map((i) => (i.path === path ? { ...i, is_favorite: fav } : i));
      showToast(fav ? 'Added to favorites' : 'Removed from favorites');
    } catch (err) {
      showToast(String(err));
    }
  }

  async function castImage(path: string) {
    try {
      await invoke<string>('cast_to_tv', { path });
      showToast('Casting to Android TV via Ecosystem Hub');
    } catch (err) {
      showToast(String(err), 6500);
    }
  }

  async function copyMedia(item: MediaItem, modeOverride?: ClipboardCopyMode) {
    const mode = modeOverride ?? config?.clipboard_copy_mode ?? 'smart';
    try {
      const res = await invoke<CopyResult>('copy_media_to_clipboard', {
        path: item.path,
        mode,
        isVideo: item.kind === 'video',
      });
      showToast(res.label);
    } catch (err) {
      showToast(`Copy error: ${err}`);
    }
  }

  async function openExternal(path: string) {
    try {
      const msg = await invoke<string>('open_in_external_player', { path });
      showToast(msg);
    } catch (err) {
      showToast(String(err));
    }
  }

  async function probeVideo(path: string) {
    if (probedVideos.has(path)) return;
    probedVideos.add(path);
    try {
      const meta = await invoke<VideoMetadata>('probe_video_metadata', { path });
      const patch = (i: MediaItem) =>
        i.path === path
          ? {
              ...i,
              duration_secs: meta.duration_secs,
              width: meta.width > 0 ? meta.width : i.width,
              height: meta.height > 0 ? meta.height : i.height,
              video_codec: meta.codec,
            }
          : i;
      libraryItems = libraryItems.map(patch);
      driveItems = driveItems.map(patch);
    } catch {
      // Leave unprobed so user can retry in lightbox if ffprobe failed transiently
    }
  }

  async function trashPaths(paths: string[]) {
    if (paths.length === 0) return;
    try {
      const res = await invoke<TrashResult>('trash_files', { paths });
      if (res.trashed.length > 0) {
        const trashedSet = new Set(res.trashed);
        libraryItems = libraryItems.filter((i) => !trashedSet.has(i.path));
        driveItems = driveItems.filter((i) => !trashedSet.has(i.path));
        if (selectedPaths.size > 0) {
          const nextSel = new Set(selectedPaths);
          for (const tp of trashedSet) nextSel.delete(tp);
          selectedPaths = nextSel;
        }
        canUndoTrash = true;
        if (lightboxIndex !== null && lightboxIndex >= filteredItems.length) {
          lightboxIndex = filteredItems.length > 0 ? filteredItems.length - 1 : null;
        }
        showToast(`Moved ${res.trashed.length} item(s) to Trash`);
      }
      if (res.errors.length > 0) showToast(`Trash error: ${res.errors[0]}`);
    } catch (err) {
      showToast(String(err));
    }
  }

  async function undoTrash() {
    try {
      const restored = await invoke<string[]>('undo_trash');
      canUndoTrash = false;
      showToast(`Restored ${restored.length} item(s)`);
      await refreshLibrary();
    } catch (err) {
      showToast(String(err));
    }
  }

  async function runDuplicateScan() {
    scanningDuplicates = true;
    try {
      duplicateGroups = await invoke<DuplicateGroup[]>('scan_duplicates', {
        includePerceptual,
      });
    } catch (err) {
      showToast(`Duplicate scan error: ${err}`);
    } finally {
      scanningDuplicates = false;
    }
  }

  async function saveSettings(next: GalleryConfig) {
    try {
      config = await invoke<GalleryConfig>('save_gallery_config', { cfg: next });
      applyTheme(config.theme_mode, config.accent_id, config.match_system_theme ?? false, autoAccentHex);
      await Promise.all([refreshLibrary(), refreshUploadStatus()]);
      showToast('Settings saved');
    } catch (err) {
      showToast(String(err));
    }
  }

  function nudgeZoom(delta: number) {
    if (!config) return;
    const nextPx = Math.min(320, Math.max(110, config.grid_cell_px + delta));
    config = { ...config, grid_cell_px: nextPx };
    invoke('save_gallery_config', { cfg: $state.snapshot(config) }).catch(() => {});
  }

  async function runPaletteAction(
    action:
      | 'settings'
      | 'toggle_theme'
      | 'duplicates'
      | 'clear_cache'
      | 'upload_status'
      | 'cast_current'
      | 'start_tv_slideshow'
      | 'compare'
      | 'refresh',
  ) {
    if (action === 'settings') {
      showSettings = true;
    } else if (action === 'toggle_theme' && config) {
      const current = findTheme(config.theme_mode, config.match_system_theme ?? false);
      const nextMode: ThemeMode = current.isLight ? 'dark' : 'light';
      await saveSettings({ ...$state.snapshot(config), theme_mode: nextMode, match_system_theme: false });
    } else if (action === 'duplicates') {
      openSection('duplicates');
    } else if (action === 'clear_cache') {
      try {
        await invoke('clear_thumb_cache');
        cacheBust += 1;
        showToast('Thumbnail cache cleared');
      } catch (err) {
        showToast(`Clear cache error: ${err}`, 5000);
      }
    } else if (action === 'upload_status') {
      await refreshUploadStatus();
      const s = uploadStatus;
      showToast(
        s
          ? `Google Photos: ${s.signed_in ? (s.paused ? 'Paused' : 'Active') : 'Signed out'} · ${s.uploaded_count} uploaded · ${s.queue_count} queued`
          : 'Google Photos status unavailable',
        4500,
      );
    } else if (action === 'cast_current') {
      const idx = lightboxIndex !== null ? lightboxIndex : selectedIndex;
      const item = idx >= 0 ? filteredItems[idx] : null;
      if (item) await castImage(item.path);
    } else if (action === 'start_tv_slideshow') {
      await startTvSlideshow();
    } else if (action === 'compare') {
      openCompare();
    } else if (action === 'refresh') {
      await refreshLibrary();
    }
  }

  function handleKeydown(e: KeyboardEvent) {
    const target = e.target as HTMLElement | null;
    const tag = target?.tagName ?? '';
    const typing = tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT';

    if ((e.ctrlKey || e.metaKey) && (e.key === 'k' || e.key === 'K')) {
      e.preventDefault();
      showCommandPalette = !showCommandPalette;
      return;
    }
    if ((e.ctrlKey || e.metaKey) && e.key === ',') {
      e.preventDefault();
      showSettings = !showSettings;
      return;
    }
    if (e.altKey && e.key === 'ArrowLeft') {
      e.preventDefault();
      goBack();
      return;
    }
    if (e.altKey && e.key === 'ArrowRight') {
      e.preventDefault();
      goForward();
      return;
    }
    if (e.key === 'Escape') {
      if (showCommandPalette) showCommandPalette = false;
      else if (showCompare) showCompare = false;
      else if (lightboxIndex !== null) lightboxIndex = null;
      else if (showSettings) showSettings = false;
      else if (target === searchInputEl && search) {
        search = '';
        searchInputEl?.blur();
      } else if (selectedPaths.size > 0) {
        selectedPaths = new Set();
      }
      return;
    }
    if (showCommandPalette || showCompare || showSettings) return;
    if (e.key === '/' && !typing && !e.ctrlKey && !e.metaKey && !e.altKey && lightboxIndex === null && section !== 'duplicates') {
      e.preventDefault();
      searchInputEl?.focus();
      searchInputEl?.select();
      return;
    }
    if (typing || section === 'duplicates') return;

    const currentIdx = lightboxIndex !== null ? lightboxIndex : selectedIndex;
    const currentItem = currentIdx >= 0 ? filteredItems[currentIdx] : null;
    const videoInLightbox = lightboxIndex !== null && currentItem?.kind === 'video';

    if (e.key === 'ArrowRight' && filteredItems.length > 0 && !videoInLightbox) {
      e.preventDefault();
      const next = Math.min(filteredItems.length - 1, currentIdx + 1);
      if (lightboxIndex !== null) lightboxIndex = next;
      else selectedIndex = next;
    } else if (e.key === 'ArrowLeft' && filteredItems.length > 0 && !videoInLightbox) {
      e.preventDefault();
      const prev = Math.max(0, currentIdx - 1);
      if (lightboxIndex !== null) lightboxIndex = prev;
      else selectedIndex = prev;
    } else if ((e.key === 'f' || e.key === 'F') && currentItem) {
      e.preventDefault();
      toggleFavorite(currentItem.path);
    } else if ((e.key === 'v' || e.key === 'V') && !e.ctrlKey && !e.metaKey && lightboxIndex === null) {
      e.preventDefault();
      openCompare();
    } else if ((e.ctrlKey || e.metaKey) && e.shiftKey && (e.key === 'c' || e.key === 'C') && currentItem) {
      e.preventDefault();
      copyMedia(currentItem, 'uri');
    } else if ((e.ctrlKey || e.metaKey) && (e.key === 'c' || e.key === 'C') && currentItem) {
      e.preventDefault();
      copyMedia(currentItem);
    } else if (e.shiftKey && (e.key === 'c' || e.key === 'C') && !e.ctrlKey && !e.metaKey) {
      e.preventDefault();
      startTvSlideshow();
    } else if ((e.key === 'o' || e.key === 'O') && !e.ctrlKey && !e.metaKey && currentItem && lightboxIndex === null) {
      e.preventDefault();
      openExternal(currentItem.path);
    } else if ((e.key === 'c' || e.key === 'C') && !e.ctrlKey && !e.metaKey && !e.shiftKey && currentItem) {
      e.preventDefault();
      castImage(currentItem.path);
    } else if (e.key === 'Delete' && currentItem) {
      e.preventDefault();
      trashPaths([currentItem.path]);
    } else if (e.key === 'Enter' && currentIdx >= 0 && lightboxIndex === null) {
      e.preventDefault();
      lightboxIndex = currentIdx;
    }
  }

  onMount(() => {
    let disposed = false;
    const unlisteners: (() => void)[] = [];
    window.addEventListener('keydown', handleKeydown);

    const mediaQuery = window.matchMedia('(prefers-color-scheme: dark)');
    const onSchemeChange = () => {
      if (config && (config.match_system_theme || config.theme_mode === 'system')) {
        applyTheme(config.theme_mode, config.accent_id, config.match_system_theme ?? false, autoAccentHex);
      }
    };
    mediaQuery.addEventListener('change', onSchemeChange);

    (async () => {
      try {
        const [loaded, streamBase, initialSec] = await Promise.all([
          invoke<GalleryConfig>('get_config'),
          invoke<string>('get_media_server_url'),
          invoke<string>('get_initial_section').catch(() => 'library'),
        ]);
        if (disposed) return;
        if (streamBase) setMediaServerBase(streamBase);
        config = loaded;
        view = loaded.default_view ?? 'grid';
        applyTheme(loaded.theme_mode, loaded.accent_id, loaded.match_system_theme ?? false, autoAccentHex);
        if (initialSec === 'pixel') {
          section = 'pixel';
          history = [{ section: 'pixel', view, folder: null, drivePath: null }];
          historyIdx = 0;
          void refreshPixelMedia();
        }

        if (loaded.sync_theme_with_pc) {
          const pcTheme = await invoke<{ mode: string; seed?: number; preset_id?: string | null } | null>('fetch_pc_theme');
          if (disposed) return;
          if (pcTheme?.seed) autoAccentHex = seedToHex(pcTheme.seed);
          if (pcTheme?.mode === 'dark' && loaded.theme_mode === 'light' && !loaded.match_system_theme) {
            applyTheme('dark', loaded.accent_id, false, autoAccentHex);
          } else if (pcTheme?.mode === 'light' && loaded.theme_mode !== 'light' && !loaded.match_system_theme && loaded.theme_mode !== 'system') {
            applyTheme('light', loaded.accent_id, false, autoAccentHex);
          } else if (autoAccentHex && loaded.accent_id === 'auto') {
            applyTheme(loaded.theme_mode, loaded.accent_id, loaded.match_system_theme ?? false, autoAccentHex);
          }
        }
        await Promise.all([refreshLibrary(), refreshUploadStatus()]);
        if (disposed) return;

        const u1 = await listen('gallery:recents-updated', () => refreshLibrary());
        const u2 = await listen<UploadStatus>('gallery:upload-status', (ev) => {
          uploadStatus = ev.payload;
        });
        const u3 = await listen<string>('gallery:theme-sync', (ev) => {
          try {
            const parsed = JSON.parse(ev.payload);
            if (parsed.seed) autoAccentHex = seedToHex(parsed.seed);
            if (config && config.sync_theme_with_pc && parsed.mode) {
              const nextMode: ThemeMode =
                parsed.mode === 'light'
                  ? 'light'
                  : config.theme_mode !== 'light'
                    ? config.theme_mode
                    : 'dark';
              applyTheme(nextMode, config.accent_id, false, autoAccentHex);
            }
          } catch {}
        });
        const u4 = await listen<PixelDropPayload>('gallery:pixel-drop', (ev) => {
          showPixelDropToast(ev.payload);
        });
        const u5 = await listen('gallery:open-pixel-tab', () => {
          openSection('pixel');
        });
        if (disposed) {
          u1(); u2(); u3(); u4(); u5();
        } else {
          unlisteners.push(u1, u2, u3, u4, u5);
        }
      } catch (err) {
        if (!disposed) showToast(`Startup error: ${err}`, 6000);
      }
    })();

    return () => {
      disposed = true;
      window.removeEventListener('keydown', handleKeydown);
      mediaQuery.removeEventListener('change', onSchemeChange);
      if (toastTimer) clearTimeout(toastTimer);
      if (pixelDropTimer) clearTimeout(pixelDropTimer);
      for (const u of unlisteners) u();
    };
  });
</script>

<div class="shell">
  <aside class="sidebar">
    <div class="sb-scroll">
      <div class="sb-section">
        <div class="sb-heading">Library</div>
        <button class={section === 'library' ? 'sb-item active' : 'sb-item'} onclick={() => openSection('library')}>
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9"><rect x="3" y="4" width="18" height="16" rx="3" /><circle cx="9" cy="10" r="1.4" /><path d="M21 16l-5-5-4 4-3-3-6 6" /></svg>
          <span>Library</span>
        </button>
        <button class={section === 'pixel' ? 'sb-item active' : 'sb-item'} onclick={() => openSection('pixel')}>
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9"><rect x="6" y="2" width="12" height="20" rx="2.5" /><line x1="10" y1="18.5" x2="14" y2="18.5" /></svg>
          <span>Pixel</span>
          {#if pixelLoaded}
            <span class={pixelOnline ? 'dot live' : 'dot paused'} title={pixelDetail}></span>
          {/if}
          {#if pixelItems.length > 0}
            <span class="sb-meta">{pixelItems.length}</span>
          {/if}
        </button>
        <button class={section === 'favorites' ? 'sb-item active' : 'sb-item'} onclick={() => openSection('favorites')}>
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9"><path d="M20.84 4.61a5.5 5.5 0 0 0-7.78 0L12 5.67l-1.06-1.06a5.5 5.5 0 0 0-7.78 7.78L12 21.23l8.84-8.84a5.5 5.5 0 0 0 0-7.78z" /></svg>
          <span>Favorites</span>
        </button>
        <button class={section === 'recents' ? 'sb-item active' : 'sb-item'} onclick={() => openSection('recents')}>
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9"><circle cx="12" cy="12" r="9" /><polyline points="12 7 12 12 15.5 14" /></svg>
          <span>Recents</span>
          {#if phoneRecentsCount > 0}
            <span class="sb-meta">{phoneRecentsCount}</span>
          {/if}
        </button>
        <button class={section === 'videos' ? 'sb-item active' : 'sb-item'} onclick={() => openSection('videos')}>
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9"><rect x="2" y="5" width="15" height="14" rx="2.5" /><polygon points="17 10 22 7 22 17 17 14 17 10" /></svg>
          <span>Videos</span>
          {#if videosCount > 0}
            <span class="sb-meta">{videosCount}</span>
          {/if}
        </button>
      </div>

      <div class="sb-section">
        <div class="sb-heading">Media Types</div>
        <button class={section === 'screenshots' ? 'sb-item active' : 'sb-item'} onclick={() => openSection('screenshots')}>
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9"><rect x="3" y="4" width="18" height="13" rx="2.5" /><path d="M8 21h8M12 17v4" /></svg>
          <span>Screenshots</span>
        </button>
        <button class={section === 'animated' ? 'sb-item active' : 'sb-item'} onclick={() => openSection('animated')}>
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9"><circle cx="12" cy="12" r="9" /><polygon points="10 8.5 16 12 10 15.5 10 8.5" /></svg>
          <span>Animated</span>
        </button>
      </div>

      <div class="sb-section">
        <div class="sb-heading-row">
          <span class="sb-heading">Folders</span>
          <button class="sb-add" onclick={addWatchedFolder} title="Add folder">+</button>
        </div>
        {#each config?.root_folders ?? [] as rf (rf)}
          <button
            class={section === 'folder' && activeFolder === rf ? 'sb-item active' : 'sb-item'}
            title={rf}
            onclick={() => openSection('folder', rf)}
          >
            <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7z" /></svg>
            <span class="trunc">{folderBaseName(rf)}</span>
          </button>
        {/each}
      </div>

      {#if drives.length > 0}
        <div class="sb-section">
          <div class="sb-heading">Drives</div>
          {#each drives as d (d.mount_path)}
            <button
              class={section === 'drive' && activeDrivePath === d.mount_path ? 'sb-item active' : 'sb-item'}
              title={d.mount_path}
              onclick={() => openSection('drive', null, d.mount_path)}
            >
              <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9"><rect x="3" y="6" width="18" height="12" rx="2.5" /><circle cx="7.5" cy="12" r="1" fill="currentColor" /><line x1="11" y1="12" x2="17" y2="12" /></svg>
              <span class="trunc">{d.name}</span>
              <span class="sb-meta">{d.free_label}</span>
            </button>
          {/each}
        </div>
      {/if}

      <div class="sb-section">
        <div class="sb-heading">Utilities</div>
        <button class={section === 'duplicates' ? 'sb-item active' : 'sb-item'} onclick={() => openSection('duplicates')}>
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9"><rect x="8" y="8" width="12" height="12" rx="2" /><path d="M4 16V6a2 2 0 0 1 2-2h10" /></svg>
          <span>Duplicates</span>
        </button>
      </div>
    </div>

    <div class="sb-footer">
      {#if config?.toolbar.show_upload_status !== false && uploadStatus?.signed_in}
        <button
          class="sb-item"
          onclick={async () => {
            try {
              uploadStatus = await invoke<UploadStatus>('set_upload_paused', {
                paused: !uploadStatus!.paused,
              });
            } catch (err) {
              showToast(`Upload toggle error: ${err}`, 5000);
            }
          }}
        >
          <span class={uploadStatus.paused ? 'dot paused' : 'dot live'}></span>
          <span>{uploadStatus.paused ? 'Photos Paused' : uploadStatus.active ? 'Uploading…' : 'Photos Sync'}</span>
        </button>
      {/if}
      <button class="sb-item" onclick={() => (showSettings = true)}>
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9"><circle cx="12" cy="12" r="3" /><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9c.26.6.85 1 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z" /></svg>
        <span>Settings</span>
      </button>
    </div>
  </aside>

  <section class="main">
    <header class="topbar">
      <div class="tb-left">
        <div class="seg-pill">
          <button class="seg-item" style="padding:4px 7px;" disabled={historyIdx <= 0} onclick={goBack} title="Back (Alt+←)">‹</button>
          <button class="seg-item" style="padding:4px 7px;" disabled={historyIdx >= history.length - 1} onclick={goForward} title="Forward (Alt+→)">›</button>
        </div>
        <h1 class="page-title">{pageTitle}</h1>
      </div>

      <div class="tb-right">
        {#if section !== 'duplicates'}
          <div class="seg-pill" role="tablist" aria-label="Media filter">
            {#each ['all', 'images', 'videos', 'favorites'] as const as mf}
              <button
                class={mediaFilter === mf ? 'seg-item active' : 'seg-item'}
                onclick={() => (mediaFilter = mf)}
              >
                {mf[0].toUpperCase() + mf.slice(1)}
              </button>
            {/each}
          </div>
        {/if}

        {#if config?.toolbar.show_favorites_filter !== false && section !== 'duplicates'}
          <div class="seg-pill">
            {#each ['years', 'months', 'days', 'all'] as const as b}
              <button
                class={timeBucket === b ? 'seg-item active' : 'seg-item'}
                onclick={() => (timeBucket = b)}
              >
                {b === 'all' ? 'All Dates' : b[0].toUpperCase() + b.slice(1)}
              </button>
            {/each}
          </div>
        {/if}

        {#if config?.toolbar.show_view_switcher !== false && section !== 'duplicates'}
          <div class="seg-pill">
            <button
              class={view === 'grid' ? 'seg-item icon-active' : 'seg-item'}
              style="padding:5px 8px;"
              title="Grid view"
              onclick={() => (view = 'grid')}
            >
              <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect x="3" y="3" width="7" height="7" rx="1.5" /><rect x="14" y="3" width="7" height="7" rx="1.5" /><rect x="3" y="14" width="7" height="7" rx="1.5" /><rect x="14" y="14" width="7" height="7" rx="1.5" /></svg>
            </button>
            <button
              class={view === 'list' ? 'seg-item icon-active' : 'seg-item'}
              style="padding:5px 8px;"
              title="List view"
              onclick={() => (view = 'list')}
            >
              <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><line x1="8" y1="6" x2="21" y2="6" /><line x1="8" y1="12" x2="21" y2="12" /><line x1="8" y1="18" x2="21" y2="18" /><circle cx="4" cy="6" r="1" fill="currentColor" /><circle cx="4" cy="12" r="1" fill="currentColor" /><circle cx="4" cy="18" r="1" fill="currentColor" /></svg>
            </button>
            <button
              class={view === 'folders' ? 'seg-item icon-active' : 'seg-item'}
              style="padding:5px 8px;"
              title="Folders view"
              onclick={() => (view = 'folders')}
            >
              <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7z" /></svg>
            </button>
          </div>
        {/if}

        {#if config?.toolbar.show_duplicates !== false && section !== 'duplicates' && view === 'grid'}
          <div class="seg-pill">
            <button class="seg-item" style="padding:4px 8px;" onclick={() => nudgeZoom(-24)} title="Smaller thumbnails">−</button>
            <button class="seg-item" style="padding:4px 8px;" onclick={() => nudgeZoom(24)} title="Larger thumbnails">+</button>
          </div>
        {/if}

        {#if config?.toolbar.show_refresh !== false}
          <button
            class="circle-btn"
            onclick={() => (section === 'pixel' ? void refreshPixelMedia() : void refreshLibrary())}
            disabled={loading || pixelLoading}
            title="Refresh"
          >↻</button>
        {/if}

        {#if selectedPaths.size >= 2 && section !== 'duplicates'}
          <button class="pill-btn primary" onclick={openCompare} title="Compare side-by-side (V)">
            Compare ({selectedPaths.size})
          </button>
        {/if}

        <button
          class="circle-btn"
          onclick={() => (showCommandPalette = true)}
          title="Command Palette (Ctrl+K)"
          aria-label="Command Palette"
        >
          <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M18 3a3 3 0 0 0-3 3v12a3 3 0 0 0 3 3 3 3 0 0 0 3-3 3 3 0 0 0-3-3H6a3 3 0 0 0-3 3 3 3 0 0 0 3 3 3 3 0 0 0 3-3V6a3 3 0 0 0-3-3 3 3 0 0 0-3 3 3 3 0 0 0 3 3h12a3 3 0 0 0 3-3 3 3 0 0 0-3-3z" /></svg>
        </button>

        {#if config?.toolbar.show_search !== false && section !== 'duplicates'}
          <div class="search-wrap">
            <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><circle cx="11" cy="11" r="7" /><line x1="21" y1="21" x2="16.65" y2="16.65" /></svg>
            <input
              bind:this={searchInputEl}
              class="search"
              type="text"
              placeholder="Search  /  (type:video, fav…)"
              bind:value={search}
            />
            {#if search}
              <button
                class="search-clear"
                title="Clear search (Esc)"
                aria-label="Clear search"
                onclick={() => {
                  search = '';
                  searchInputEl?.focus();
                }}
              >×</button>
            {/if}
          </div>
        {/if}

        <button
          class="circle-btn"
          onclick={() => (showSettings = true)}
          title="Paramètres / Settings (Ctrl+,)"
          aria-label="Settings"
        >
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="12" cy="12" r="3" /><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9c.26.6.85 1 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z" /></svg>
        </button>
      </div>
    </header>

    <main class={section !== 'duplicates' && (view === 'grid' || view === 'list') ? 'content virtual' : 'content'}>
      {#if section === 'library' && !memoryDismissed && config?.show_memory_strip !== false && !activeMemory && !search.trim() && memoryHighlights.length > 0 && view !== 'folders'}
        <MemoryStrip
          highlights={memoryHighlights}
          onOpenHighlight={(h) => {
            activeMemory = h;
            view = 'grid';
          }}
          onDismiss={() => (memoryDismissed = true)}
        />
      {/if}
      {#if section === 'pixel' && (!pixelOnline || pixelLoading)}
        <div class="mem-banner">
          <span>
            <span class={pixelOnline ? 'dot live' : 'dot paused'} style="display:inline-block;margin-right:6px;vertical-align:middle;"></span>
            <strong>{pixelLoading ? 'Syncing Pixel media…' : pixelDetail}</strong>
          </span>
          <button class="pill-btn" onclick={() => void refreshPixelMedia()} disabled={pixelLoading}>
            {pixelLoading ? 'Syncing…' : 'Reconnect'}
          </button>
        </div>
      {/if}
      {#if activeMemory}
        <div class="mem-banner">
          <span><strong>{activeMemory.title}</strong> · {filteredItems.length} item{filteredItems.length === 1 ? '' : 's'}</span>
          <button class="pill-btn" onclick={() => (activeMemory = null)}>Back to Library</button>
        </div>
      {/if}
      {#if section === 'duplicates'}
        <DuplicatesView
          groups={duplicateGroups}
          scanning={scanningDuplicates}
          {includePerceptual}
          canUndo={canUndoTrash}
          onTogglePerceptual={(val) => {
            includePerceptual = val;
            runDuplicateScan();
          }}
          onRescan={runDuplicateScan}
          onCleanUp={async (paths) => {
            await trashPaths(paths);
            await runDuplicateScan();
          }}
          onUndo={async () => {
            await undoTrash();
            await runDuplicateScan();
          }}
        />
      {:else if view === 'folders'}
        <FoldersView
          folders={filteredFolders}
          {phoneRecentsCount}
          onOpenFolder={(folderPath) => {
            view = 'grid';
            openSection('folder', folderPath);
          }}
          onOpenRecents={() => {
            view = 'grid';
            openSection('recents');
          }}
        />
      {:else if view === 'list'}
        <div class="view-host">
          <ListView
            items={filteredItems}
            {selectedIndex}
            {selectedPaths}
            {cacheBust}
            resetKey={scrollResetKey}
            onSelect={(idx) => (selectedIndex = idx)}
            onToggleSelectPath={toggleSelectPath}
            onOpen={(idx) => (lightboxIndex = idx)}
            onToggleFavorite={toggleFavorite}
            onProbeVideo={probeVideo}
          />
        </div>
      {:else}
        <div class="view-host">
          <GridView
            items={filteredItems}
            cellPx={config?.grid_cell_px ?? 190}
            tier={config?.thumbnail_size ?? 'large'}
            {timeBucket}
            {selectedIndex}
            {selectedPaths}
            {cacheBust}
            resetKey={scrollResetKey}
            onSelect={(idx) => (selectedIndex = idx)}
            onToggleSelectPath={toggleSelectPath}
            onOpen={(idx) => (lightboxIndex = idx)}
            onToggleFavorite={toggleFavorite}
            onProbeVideo={probeVideo}
          />
        </div>
      {/if}
    </main>
  </section>
</div>

{#if lightboxIndex !== null && filteredItems.length > 0 && config}
  <Lightbox
    items={filteredItems}
    index={lightboxIndex}
    {config}
    onClose={() => (lightboxIndex = null)}
    onChangeIndex={(idx) => (lightboxIndex = idx)}
    onToggleFavorite={toggleFavorite}
    onCopy={(it) => copyMedia(it)}
    onCopyUri={(it) => copyMedia(it, 'uri')}
    onCast={castImage}
    onTrash={(p) => trashPaths([p])}
    onOpenExternal={openExternal}
    onProbeVideo={probeVideo}
    onSaveToPc={savePixelToPc}
    onNotify={(msg) => showToast(msg, 4200)}
    onImageEdited={() => refreshLibrary()}
  />
{/if}

{#if showCompare && compareItems.length > 0}
  <CompareView
    items={compareItems}
    onClose={() => (showCompare = false)}
    onKeepBest={(path) => {
      showToast(`Marked best copy: ${path.split('/').pop() ?? path}`);
    }}
    onTrash={(path) => trashPaths([path])}
  />
{/if}

{#if showCommandPalette && config}
  <CommandPalette
    folders={config.root_folders}
    canCompare={compareItems.length >= 2}
    hasActiveItem={(lightboxIndex !== null ? lightboxIndex : selectedIndex) >= 0}
    onClose={() => (showCommandPalette = false)}
    onOpenSection={(s, f) => openSection(s, f ?? null)}
    onSelectTheme={(m) => {
      if (config) saveSettings({ ...$state.snapshot(config), theme_mode: m, match_system_theme: false });
    }}
    onSelectAccent={(a) => {
      if (config) saveSettings({ ...$state.snapshot(config), accent_id: a });
    }}
    onAction={runPaletteAction}
  />
{/if}

{#if tvSlideshowActive && tvSlideshowPaths.length > 0}
  <TvSlideshowBar
    currentName={tvSlideshowPaths[tvSlideshowIdx]?.split('/').pop() ?? ''}
    index={tvSlideshowIdx}
    total={tvSlideshowPaths.length}
    playing={tvSlideshowPlaying}
    intervalSecs={tvSlideshowInterval}
    onPrev={() => {
      tvSlideshowIdx = (tvSlideshowIdx - 1 + tvSlideshowPaths.length) % tvSlideshowPaths.length;
      void castSlideAt(tvSlideshowIdx);
    }}
    onNext={() => {
      tvSlideshowIdx = (tvSlideshowIdx + 1) % tvSlideshowPaths.length;
      void castSlideAt(tvSlideshowIdx);
    }}
    onTogglePlay={() => (tvSlideshowPlaying = !tvSlideshowPlaying)}
    onChangeInterval={(secs) => (tvSlideshowInterval = secs)}
    onStop={() => {
      tvSlideshowActive = false;
      tvSlideshowPlaying = false;
      invoke('stop_tv_cast').catch(() => {});
      showToast('TV Slideshow stopped');
    }}
  />
{/if}

{#if pixelDrop}
  <div class="pixel-toast" role="status">
    <span class="pixel-msg">New from Pixel: <strong>{pixelDrop.name}</strong></span>
    <div class="pixel-actions">
      <button
        class="px-btn primary"
        onclick={async () => {
          const drop = pixelDrop!;
          pixelDrop = null;
          await refreshLibrary();
          const idx = filteredItems.findIndex((i) => i.path === drop.path);
          if (idx >= 0) lightboxIndex = idx;
          else {
            section = 'recents';
            const rIdx = libraryItems.findIndex((i) => i.path === drop.path);
            if (rIdx >= 0) lightboxIndex = rIdx;
          }
        }}
      >Open</button>
      <button
        class="px-btn"
        onclick={() => {
          const drop = pixelDrop!;
          copyMedia({
            path: drop.path,
            name: drop.name,
            folder: '',
            ext: drop.name.split('.').pop() ?? '',
            kind: drop.kind,
            size_bytes: 0,
            width: 0,
            height: 0,
            duration_secs: null,
            video_codec: null,
            modified_at: 0,
            is_favorite: false,
            is_phone_recent: true,
            is_screenshot: false,
            is_animated: false,
          });
        }}
      >Copy</button>
      <button class="px-btn" onclick={() => castImage(pixelDrop!.path)}>Cast TV</button>
      <button class="px-close" aria-label="Dismiss" onclick={() => (pixelDrop = null)}>×</button>
    </div>
  </div>
{/if}

{#if showSettings && config}
  <SettingsModal
    {config}
    {uploadStatus}
    {autoAccentHex}
    onPreviewTheme={(m: ThemeMode, a: AccentId, ms: boolean) => applyTheme(m, a, ms, autoAccentHex)}
    onSave={saveSettings}
    onPickFolder={() => invoke<string | null>('pick_folder')}
    onGoogleSignIn={async (clientId: string, clientSecret: string) => {
      if (config) {
        config = {
          ...config,
          google_client_id: clientId.trim(),
          google_client_secret: clientSecret.trim(),
        };
      }
      try {
        const msg = await invoke<string>('google_photos_sign_in', {
          clientId,
          clientSecret,
        });
        showToast(msg, 4500);
      } catch (err) {
        showToast(String(err), 7000);
      } finally {
        await refreshUploadStatus();
      }
    }}
    onGoogleSignOut={async () => {
      uploadStatus = await invoke<UploadStatus>('google_photos_sign_out');
      showToast('Signed out of Google Photos');
    }}
    onToggleUploadPaused={async (paused) => {
      uploadStatus = await invoke<UploadStatus>('set_upload_paused', { paused });
    }}
    onCacheCleared={() => {
      cacheBust += 1;
      showToast('Thumbnail cache cleared');
    }}
    onClose={() => {
      if (config) applyTheme(config.theme_mode, config.accent_id, config.match_system_theme ?? false, autoAccentHex);
      showSettings = false;
    }}
  />
{/if}

{#if toast}
  <div class="toast">{toast}</div>
{/if}

<style>
  .shell {
    height: 100%;
    display: grid;
    grid-template-columns: 224px 1fr;
    background: var(--main-bg);
  }

  .sidebar {
    background: var(--sidebar-bg);
    border-right: 1px solid var(--hairline);
    display: flex;
    flex-direction: column;
    min-height: 0;
  }

  .sb-scroll {
    flex: 1;
    overflow-y: auto;
    padding: 14px 10px 8px;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .sb-section {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .sb-heading-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding-right: 6px;
  }

  .sb-heading {
    font-size: 11px;
    font-weight: 700;
    color: var(--ink-muted);
    padding: 0 10px 4px;
  }

  .sb-add {
    width: 20px;
    height: 20px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--ink-muted);
    font-size: 15px;
    display: grid;
    place-items: center;
    margin-bottom: 4px;
  }

  .sb-add:hover {
    background: var(--surface-alt);
    color: var(--ink);
  }

  .sb-item {
    width: 100%;
    border: 0;
    background: transparent;
    color: var(--ink);
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 7px 10px;
    border-radius: 9px;
    font-size: 13px;
    font-weight: 600;
    text-align: left;
  }

  .sb-item svg {
    color: var(--accent);
    flex: none;
  }

  .sb-item:hover {
    background: color-mix(in srgb, var(--ink) 5%, transparent);
  }

  .sb-item.active {
    background: var(--accent-soft);
    color: var(--accent);
  }

  .trunc {
    flex: 1;
    min-width: 0;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .sb-meta {
    margin-left: auto;
    font-size: 11px;
    font-weight: 600;
    color: var(--ink-muted);
    white-space: nowrap;
  }

  .sb-footer {
    border-top: 1px solid var(--hairline);
    padding: 8px 10px 10px;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .dot {
    width: 8px;
    height: 8px;
    border-radius: 999px;
    flex: none;
  }

  .dot.live {
    background: #16a34a;
  }

  .dot.paused {
    background: #d97706;
  }

  .main {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    background: var(--main-bg);
  }

  .topbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 10px 16px;
    border-bottom: 1px solid var(--hairline);
    flex-wrap: wrap;
  }

  .tb-left,
  .tb-right {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }

  .page-title {
    margin: 0 2px;
    font-size: 16px;
    font-weight: 800;
    color: var(--ink);
  }

  .search-wrap {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 0 10px;
    height: 32px;
    border-radius: 999px;
    border: 1px solid var(--border);
    background: var(--pill-bg);
    color: var(--text-muted);
  }

  .search-wrap:focus-within {
    border-color: var(--accent);
    background: var(--bg);
    color: var(--text);
  }

  .search {
    width: 175px;
    border: 0;
    background: transparent;
    color: var(--text);
    font-size: 12px;
    outline: none;
    padding: 4px 0;
  }

  .search-clear {
    width: 18px;
    height: 18px;
    border: 0;
    border-radius: 999px;
    background: var(--surface-2);
    color: var(--text-muted);
    display: grid;
    place-items: center;
    font-size: 13px;
    padding: 0;
    line-height: 1;
  }

  .search-clear:hover {
    color: var(--text);
  }

  .mem-banner {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 8px 16px;
    border-bottom: 1px solid var(--border);
    background: var(--accent-soft);
    color: var(--accent);
    font-size: 13px;
    flex: none;
  }

  .pixel-toast {
    position: fixed;
    top: 62px;
    right: 18px;
    z-index: 210;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 10px 14px;
    border-radius: 14px;
    background: var(--surface);
    color: var(--text);
    border: 1px solid var(--accent);
    box-shadow: 0 12px 32px rgba(0, 0, 0, 0.28);
    max-width: min(520px, calc(100vw - 32px));
    font-size: 13px;
  }

  .pixel-msg {
    min-width: 0;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .pixel-actions {
    display: flex;
    align-items: center;
    gap: 5px;
    flex: none;
  }

  .px-btn {
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--text);
    border-radius: 999px;
    padding: 4px 10px;
    font-size: 12px;
    font-weight: 700;
  }

  .px-btn.primary {
    background: var(--accent);
    color: var(--accent-ink);
    border-color: transparent;
  }

  .px-close {
    border: 0;
    background: transparent;
    color: var(--text-muted);
    font-size: 16px;
    padding: 0 4px;
  }

  .content {
    flex: 1;
    overflow-y: auto;
    min-height: 0;
  }

  .content.virtual {
    overflow: hidden;
    display: flex;
    flex-direction: column;
    position: relative;
  }

  .view-host {
    flex: 1 1 0;
    min-height: 0;
    width: 100%;
    position: relative;
    overflow: hidden;
    display: flex;
    flex-direction: column;
  }

  .toast {
    position: fixed;
    bottom: 20px;
    left: 50%;
    transform: translateX(-50%);
    z-index: 200;
    padding: 8px 16px;
    border-radius: 999px;
    background: var(--ink);
    color: var(--main-bg);
    font-size: 13px;
    font-weight: 600;
    box-shadow: 0 8px 20px rgba(0, 0, 0, 0.22);
  }
</style>
