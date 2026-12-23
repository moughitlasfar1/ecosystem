<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { applyTheme } from './lib/theme';
  import type {
    DuplicateGroup,
    FolderSummary,
    GalleryConfig,
    MediaItem,
    ScanResult,
    TrashResult,
    UploadStatus,
    ViewMode,
  } from './lib/types';
  import GridView from './components/GridView.svelte';
  import ListView from './components/ListView.svelte';
  import FoldersView from './components/FoldersView.svelte';
  import Lightbox from './components/Lightbox.svelte';
  import DuplicateModal from './components/DuplicateModal.svelte';
  import SettingsModal from './components/SettingsModal.svelte';

  interface NavEntry {
    view: ViewMode;
    folder: string | null;
  }

  let config = $state<GalleryConfig | null>(null);
  let items = $state<MediaItem[]>([]);
  let folders = $state<FolderSummary[]>([]);
  let phoneRecentsCount = $state(0);
  let loading = $state(false);
  let search = $state('');
  let favoritesOnly = $state(false);

  let view = $state<ViewMode>('grid');
  let activeFolder = $state<string | null>(null);
  let history = $state<NavEntry[]>([{ view: 'grid', folder: null }]);
  let historyIdx = $state(0);

  let selectedIndex = $state(-1);
  let lightboxIndex = $state<number | null>(null);
  let showSettings = $state(false);
  let showDuplicates = $state(false);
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

  let filteredItems = $derived.by(() => {
    const q = search.trim().toLowerCase();
    return items.filter((item) => {
      if (view === 'recents' && !item.is_phone_recent) return false;
      if (activeFolder && item.folder !== activeFolder) return false;
      if (favoritesOnly && !item.is_favorite) return false;
      if (q && !item.name.toLowerCase().includes(q) && !item.folder.toLowerCase().includes(q)) {
        return false;
      }
      return true;
    });
  });

  function navigate(nextView: ViewMode, nextFolder: string | null = null) {
    view = nextView;
    activeFolder = nextFolder;
    selectedIndex = -1;
    const sliced = history.slice(0, historyIdx + 1);
    sliced.push({ view: nextView, folder: nextFolder });
    history = sliced;
    historyIdx = sliced.length - 1;
  }

  function goBack() {
    if (historyIdx <= 0) return;
    historyIdx -= 1;
    view = history[historyIdx].view;
    activeFolder = history[historyIdx].folder;
    selectedIndex = -1;
  }

  function goForward() {
    if (historyIdx >= history.length - 1) return;
    historyIdx += 1;
    view = history[historyIdx].view;
    activeFolder = history[historyIdx].folder;
    selectedIndex = -1;
  }

  async function refreshLibrary() {
    loading = true;
    try {
      const res = await invoke<ScanResult>('scan_library');
      items = res.items;
      folders = res.folders;
      phoneRecentsCount = res.phone_recents_count;
    } catch (err) {
      showToast(`Scan error: ${err}`);
    } finally {
      loading = false;
    }
  }

  async function refreshUploadStatus() {
    try {
      uploadStatus = await invoke<UploadStatus>('get_upload_status');
    } catch {}
  }

  async function toggleFavorite(path: string) {
    try {
      const fav = await invoke<boolean>('toggle_favorite', { path });
      items = items.map((i) => (i.path === path ? { ...i, is_favorite: fav } : i));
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
        items = items.filter((i) => !trashedSet.has(i.path));
        canUndoTrash = true;
        if (lightboxIndex !== null && lightboxIndex >= filteredItems.length) {
          lightboxIndex = filteredItems.length > 0 ? filteredItems.length - 1 : null;
        }
        showToast(`Moved ${res.trashed.length} item(s) to Trash`);
      }
      if (res.errors.length > 0) {
        showToast(`Trash error: ${res.errors[0]}`);
      }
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
    showDuplicates = true;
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
      await refreshLibrary();
      await refreshUploadStatus();
      showToast('Settings saved');
    } catch (err) {
      showToast(String(err));
    }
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
      else if (showDuplicates) showDuplicates = false;
      return;
    }
    if (typing || showSettings || showDuplicates) return;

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
      if (pcTheme?.mode === 'light' && config.theme_mode !== 'light') {
        applyTheme('light', config.accent_id);
      }
    }
    await Promise.all([refreshLibrary(), refreshUploadStatus()]);

    const unlistenRecents = await listen('gallery:recents-updated', () => {
      refreshLibrary();
    });
    const unlistenUpload = await listen<UploadStatus>('gallery:upload-status', (ev) => {
      uploadStatus = ev.payload;
    });
    const unlistenTheme = await listen<string>('gallery:theme-sync', (ev) => {
      try {
        const parsed = JSON.parse(ev.payload);
        if (config && config.sync_theme_with_pc && parsed.mode) {
          applyTheme(parsed.mode === 'light' ? 'light' : config.theme_mode, config.accent_id);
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
  <header class="toolbar">
    <div class="nav-group">
      <button class="icon-btn" disabled={historyIdx <= 0} onclick={goBack} title="Back (Alt+←)">←</button>
      <button class="icon-btn" disabled={historyIdx >= history.length - 1} onclick={goForward} title="Forward (Alt+→)">→</button>
      <strong class="brand">Ecosystem Gallery</strong>
      {#if activeFolder}
        <span class="crumb">/ {activeFolder.split('/').pop()}</span>
        <button class="btn" onclick={() => navigate(view, null)}>All</button>
      {/if}
    </div>

    <div class="tools">
      {#if config?.toolbar.show_search !== false}
        <input
          class="search"
          type="search"
          placeholder="Search images…"
          bind:value={search}
        />
      {/if}

      {#if config?.toolbar.show_view_switcher !== false}
        <div class="seg">
          <button class="btn" class:btn-active={view === 'grid'} onclick={() => navigate('grid', activeFolder)}>Grid</button>
          <button class="btn" class:btn-active={view === 'list'} onclick={() => navigate('list', activeFolder)}>List</button>
          <button class="btn" class:btn-active={view === 'folders'} onclick={() => navigate('folders', null)}>Folders</button>
          <button class="btn" class:btn-active={view === 'recents'} onclick={() => navigate('recents', null)}>
            Phone ({phoneRecentsCount})
          </button>
        </div>
      {/if}

      {#if config?.toolbar.show_favorites_filter !== false}
        <button
          class="btn"
          class:btn-active={favoritesOnly}
          onclick={() => (favoritesOnly = !favoritesOnly)}
          title="Filter favorites"
        >★</button>
      {/if}

      {#if config?.toolbar.show_duplicates !== false}
        <button class="btn" onclick={runDuplicateScan}>Duplicates</button>
      {/if}

      {#if config?.toolbar.show_refresh !== false}
        <button class="icon-btn" onclick={refreshLibrary} disabled={loading} title="Refresh">↻</button>
      {/if}

      {#if config?.toolbar.show_upload_status !== false && uploadStatus?.signed_in}
        <button
          class="btn"
          onclick={async () => {
            uploadStatus = await invoke<UploadStatus>('set_upload_paused', {
              paused: !uploadStatus!.paused,
            });
          }}
        >
          {uploadStatus.paused ? 'Photos Paused' : uploadStatus.active ? 'Uploading…' : 'Photos Sync'}
        </button>
      {/if}

      <button class="icon-btn" onclick={() => (showSettings = true)} title="Settings (Ctrl+,)">⚙</button>
    </div>
  </header>

  <main class="content">
    {#if view === 'folders'}
      <FoldersView
        {folders}
        {phoneRecentsCount}
        onOpenFolder={(folderPath) => navigate('grid', folderPath)}
        onOpenRecents={() => navigate('recents', null)}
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
        cellPx={config?.grid_cell_px ?? 196}
        tier={config?.thumbnail_size ?? 'large'}
        {selectedIndex}
        onSelect={(idx) => (selectedIndex = idx)}
        onOpen={(idx) => (lightboxIndex = idx)}
        onToggleFavorite={toggleFavorite}
      />
    {/if}
  </main>

  <footer class="statusbar">
    <span>{filteredItems.length} item{filteredItems.length === 1 ? '' : 's'}{loading ? ' · Scanning…' : ''}</span>
    <span class="hints">F: Favorite · C: Cast TV · Ctrl+C: Copy · Del: Trash · Ctrl+,: Settings</span>
  </footer>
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

{#if showDuplicates}
  <DuplicateModal
    groups={duplicateGroups}
    scanning={scanningDuplicates}
    {includePerceptual}
    onTogglePerceptual={(val) => {
      includePerceptual = val;
      runDuplicateScan();
    }}
    onRescan={runDuplicateScan}
    onTrashSelected={async (paths) => {
      await trashPaths(paths);
      await runDuplicateScan();
    }}
    onUndo={async () => {
      await undoTrash();
      await runDuplicateScan();
    }}
    canUndo={canUndoTrash}
    onClose={() => (showDuplicates = false)}
  />
{/if}

{#if showSettings && config}
  <SettingsModal
    {config}
    {uploadStatus}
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
    onClose={() => (showSettings = false)}
  />
{/if}

{#if toast}
  <div class="toast">{toast}</div>
{/if}

<style>
  .shell {
    height: 100%;
    display: flex;
    flex-direction: column;
    background: var(--bg);
  }

  .toolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 8px 14px;
    background: var(--surface);
    border-bottom: 1px solid var(--outline);
    flex-wrap: wrap;
  }

  .nav-group,
  .tools,
  .seg {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .brand {
    font-size: 15px;
    font-weight: 800;
    margin: 0 4px;
  }

  .crumb {
    font-size: 13px;
    color: var(--ink-muted);
  }

  .search {
    width: 190px;
    padding: 7px 10px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--outline);
    background: var(--surface-alt);
    font-size: 13px;
  }

  .content {
    flex: 1;
    overflow: auto;
  }

  .statusbar {
    display: flex;
    justify-content: space-between;
    padding: 5px 14px;
    font-size: 11px;
    color: var(--ink-muted);
    background: var(--surface);
    border-top: 1px solid var(--outline);
  }

  .hints {
    opacity: 0.85;
  }

  .toast {
    position: fixed;
    bottom: 36px;
    left: 50%;
    transform: translateX(-50%);
    z-index: 200;
    padding: 8px 16px;
    border-radius: 99px;
    background: var(--surface-high);
    color: var(--ink);
    border: 1px solid var(--accent);
    font-size: 13px;
    font-weight: 600;
  }
</style>
