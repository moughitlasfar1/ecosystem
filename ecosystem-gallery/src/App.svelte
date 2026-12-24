<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { applyTheme } from './lib/theme';
  import {
    folderBaseName,
    type AccentId,
    type DriveInfo,
    type DuplicateGroup,
    type FolderSummary,
    type GalleryConfig,
    type MediaItem,
    type ScanResult,
    type SidebarSection,
    type ThemeMode,
    type TimeBucket,
    type TrashResult,
    type UploadStatus,
    type ViewMode,
  } from './lib/types';
  import GridView from './components/GridView.svelte';
  import ListView from './components/ListView.svelte';
  import FoldersView from './components/FoldersView.svelte';
  import DuplicatesView from './components/DuplicatesView.svelte';
  import Lightbox from './components/Lightbox.svelte';
  import SettingsModal from './components/SettingsModal.svelte';

  interface NavEntry {
    section: SidebarSection;
    view: ViewMode;
    folder: string | null;
    drivePath: string | null;
  }

  let config = $state<GalleryConfig | null>(null);
  let libraryItems = $state<MediaItem[]>([]);
  let driveItems = $state<MediaItem[]>([]);
  let folders = $state<FolderSummary[]>([]);
  let drives = $state<DriveInfo[]>([]);
  let phoneRecentsCount = $state(0);
  let loading = $state(false);
  let search = $state('');

  let section = $state<SidebarSection>('library');
  let view = $state<ViewMode>('grid');
  let timeBucket = $state<TimeBucket>('all');
  let activeFolder = $state<string | null>(null);
  let activeDrivePath = $state<string | null>(null);
  let history = $state<NavEntry[]>([{ section: 'library', view: 'grid', folder: null, drivePath: null }]);
  let historyIdx = $state(0);

  let selectedIndex = $state(-1);
  let lightboxIndex = $state<number | null>(null);
  let showSettings = $state(false);
  let scanningDuplicates = $state(false);
  let includePerceptual = $state(false);
  let duplicateGroups = $state<DuplicateGroup[]>([]);
  let canUndoTrash = $state(false);
  let uploadStatus = $state<UploadStatus | null>(null);
  let toast = $state('');
  let toastTimer: ReturnType<typeof setTimeout> | null = null;

  function showToast(msg: string) {
    toast = msg;
    if (toastTimer) clearTimeout(toastTimer);
    toastTimer = setTimeout(() => (toast = ''), 3200);
  }

  let activeItems = $derived(section === 'drive' ? driveItems : libraryItems);

  let filteredItems = $derived.by(() => {
    const q = search.trim().toLowerCase();
    return activeItems.filter((item) => {
      if (section === 'favorites' && !item.is_favorite) return false;
      if (section === 'recents' && !item.is_phone_recent) return false;
      if (section === 'screenshots' && !item.is_screenshot) return false;
      if (section === 'animated' && !item.is_animated) return false;
      if (section === 'folder' && activeFolder && !item.path.startsWith(activeFolder)) return false;
      if (q && !item.name.toLowerCase().includes(q) && !item.folder.toLowerCase().includes(q)) {
        return false;
      }
      return true;
    });
  });

  let pageTitle = $derived.by(() => {
    if (section === 'library') return 'Library';
    if (section === 'favorites') return 'Favorites';
    if (section === 'recents') return 'Recents';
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
    selectedIndex = -1;
    const sliced = history.slice(0, historyIdx + 1);
    sliced.push(entry);
    history = sliced;
    historyIdx = sliced.length - 1;
  }

  function openSection(next: SidebarSection, folder: string | null = null, drivePath: string | null = null) {
    const nextView = next === 'duplicates' ? view : view;
    pushNav({ section: next, view: nextView, folder, drivePath });
    if (next === 'duplicates') {
      runDuplicateScan();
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
    selectedIndex = -1;
  }

  function goForward() {
    if (historyIdx >= history.length - 1) return;
    historyIdx += 1;
    const e = history[historyIdx];
    section = e.section;
    view = e.view;
    activeFolder = e.folder;
    activeDrivePath = e.drivePath;
    selectedIndex = -1;
  }

  async function refreshLibrary() {
    loading = true;
    try {
      const [res, drv] = await Promise.all([
        invoke<ScanResult>('scan_library'),
        invoke<DriveInfo[]>('list_mounted_drives'),
      ]);
      libraryItems = res.items;
      folders = res.folders;
      phoneRecentsCount = res.phone_recents_count;
      drives = drv;
    } catch (err) {
      showToast(`Scan error: ${err}`);
    } finally {
      loading = false;
    }
  }

  async function loadDrive(path: string) {
    loading = true;
    try {
      const res = await invoke<ScanResult>('scan_folder_on_demand', { path });
      driveItems = res.items;
    } catch (err) {
      showToast(`Drive scan error: ${err}`);
    } finally {
      loading = false;
    }
  }

  async function refreshUploadStatus() {
    try {
      uploadStatus = await invoke<UploadStatus>('get_upload_status');
    } catch {}
  }

  async function addWatchedFolder() {
    const picked = await invoke<string | null>('pick_folder');
    if (!picked || !config) return;
    if (!config.root_folders.includes(picked)) {
      await saveSettings({ ...config, root_folders: [...config.root_folders, picked] });
    }
  }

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
      showToast(String(err));
    }
  }

  async function copyImage(path: string) {
    try {
      await invoke<string>('copy_image_to_ecosystem', { path });
      showToast('Copied image to Ecosystem clipboard');
    } catch (err) {
      showToast(String(err));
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
      applyTheme(config.theme_mode, config.accent_id);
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
    invoke('save_gallery_config', { cfg: config }).catch(() => {});
  }

  function handleKeydown(e: KeyboardEvent) {
    const tag = (e.target as HTMLElement | null)?.tagName ?? '';
    const typing = tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT';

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
      if (lightboxIndex !== null) lightboxIndex = null;
      else if (showSettings) showSettings = false;
      return;
    }
    if (typing || showSettings || section === 'duplicates') return;

    const currentIdx = lightboxIndex !== null ? lightboxIndex : selectedIndex;
    const currentItem = currentIdx >= 0 ? filteredItems[currentIdx] : null;

    if (e.key === 'ArrowRight' && filteredItems.length > 0) {
      e.preventDefault();
      const next = Math.min(filteredItems.length - 1, currentIdx + 1);
      if (lightboxIndex !== null) lightboxIndex = next;
      else selectedIndex = next;
    } else if (e.key === 'ArrowLeft' && filteredItems.length > 0) {
      e.preventDefault();
      const prev = Math.max(0, currentIdx - 1);
      if (lightboxIndex !== null) lightboxIndex = prev;
      else selectedIndex = prev;
    } else if ((e.key === 'f' || e.key === 'F') && currentItem) {
      e.preventDefault();
      toggleFavorite(currentItem.path);
    } else if ((e.ctrlKey || e.metaKey) && (e.key === 'c' || e.key === 'C') && currentItem) {
      e.preventDefault();
      copyImage(currentItem.path);
    } else if ((e.key === 'c' || e.key === 'C') && !e.ctrlKey && !e.metaKey && currentItem) {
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

  onMount(async () => {
    window.addEventListener('keydown', handleKeydown);
    config = await invoke<GalleryConfig>('get_config');
    applyTheme(config.theme_mode, config.accent_id);
    if (config.sync_theme_with_pc) {
      const pcTheme = await invoke<{ mode: string } | null>('fetch_pc_theme');
      if (pcTheme?.mode === 'dark' && config.theme_mode === 'light') {
        applyTheme('dark', config.accent_id);
      } else if (pcTheme?.mode === 'light' && config.theme_mode !== 'light') {
        applyTheme('light', config.accent_id);
      }
    }
    await Promise.all([refreshLibrary(), refreshUploadStatus()]);

    const unlistenRecents = await listen('gallery:recents-updated', () => refreshLibrary());
    const unlistenUpload = await listen<UploadStatus>('gallery:upload-status', (ev) => {
      uploadStatus = ev.payload;
    });
    const unlistenTheme = await listen<string>('gallery:theme-sync', (ev) => {
      try {
        const parsed = JSON.parse(ev.payload);
        if (config && config.sync_theme_with_pc && parsed.mode) {
          applyTheme(parsed.mode === 'light' ? 'light' : 'dark', config.accent_id);
        }
      } catch {}
    });

    return () => {
      window.removeEventListener('keydown', handleKeydown);
      unlistenRecents();
      unlistenUpload();
      unlistenTheme();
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
            uploadStatus = await invoke<UploadStatus>('set_upload_paused', {
              paused: !uploadStatus!.paused,
            });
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
        {#if config?.toolbar.show_favorites_filter !== false && section !== 'duplicates'}
          <div class="seg-pill">
            {#each ['years', 'months', 'days', 'all'] as const as b}
              <button
                class={timeBucket === b ? 'seg-item active' : 'seg-item'}
                onclick={() => (timeBucket = b)}
              >
                {b === 'all' ? 'All Photos' : b[0].toUpperCase() + b.slice(1)}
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
          <button class="circle-btn" onclick={refreshLibrary} disabled={loading} title="Refresh">↻</button>
        {/if}

        {#if config?.toolbar.show_search !== false && section !== 'duplicates'}
          <input class="search" type="search" placeholder="Search" bind:value={search} />
        {/if}
      </div>
    </header>

    <main class="content">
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
          {folders}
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
        <ListView
          items={filteredItems}
          {selectedIndex}
          onSelect={(idx) => (selectedIndex = idx)}
          onOpen={(idx) => (lightboxIndex = idx)}
          onToggleFavorite={toggleFavorite}
        />
      {:else}
        <GridView
          items={filteredItems}
          cellPx={config?.grid_cell_px ?? 190}
          tier={config?.thumbnail_size ?? 'large'}
          {timeBucket}
          {selectedIndex}
          onSelect={(idx) => (selectedIndex = idx)}
          onOpen={(idx) => (lightboxIndex = idx)}
          onToggleFavorite={toggleFavorite}
        />
      {/if}
    </main>
  </section>
</div>

{#if lightboxIndex !== null && filteredItems.length > 0}
  <Lightbox
    items={filteredItems}
    index={lightboxIndex}
    onClose={() => (lightboxIndex = null)}
    onChangeIndex={(idx) => (lightboxIndex = idx)}
    onToggleFavorite={toggleFavorite}
    onCopy={copyImage}
    onCast={castImage}
    onTrash={(p) => trashPaths([p])}
  />
{/if}

{#if showSettings && config}
  <SettingsModal
    {config}
    {uploadStatus}
    onPreviewTheme={(m: ThemeMode, a: AccentId) => applyTheme(m, a)}
    onSave={saveSettings}
    onPickFolder={() => invoke<string | null>('pick_folder')}
    onGoogleSignIn={async () => {
      try {
        const msg = await invoke<string>('google_photos_sign_in');
        showToast(msg);
        await refreshUploadStatus();
      } catch (err) {
        showToast(String(err));
      }
    }}
    onGoogleSignOut={async () => {
      uploadStatus = await invoke<UploadStatus>('google_photos_sign_out');
      showToast('Signed out of Google Photos');
    }}
    onToggleUploadPaused={async (paused) => {
      uploadStatus = await invoke<UploadStatus>('set_upload_paused', { paused });
    }}
    onClose={() => {
      if (config) applyTheme(config.theme_mode, config.accent_id);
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

  .search {
    width: 148px;
    padding: 6px 11px;
    border-radius: 999px;
    border: 1px solid var(--hairline);
    background: var(--pill-bg);
    font-size: 12px;
    outline: none;
  }

  .search:focus {
    border-color: var(--accent);
    background: var(--main-bg);
  }

  .content {
    flex: 1;
    overflow-y: auto;
    min-height: 0;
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
