<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { ACCENTS, THEMES, findAccent } from '../lib/theme';
  import {
    formatBytes,
    formatDate,
    type AccentId,
    type ClipboardCopyMode,
    type EcosystemStatus,
    type GalleryConfig,
    type SortOrder,
    type ThemeMode,
    type ThumbCacheStats,
    type UploadStatus,
    type VideoPlayerPref,
    type ViewMode,
  } from '../lib/types';

  type SettingsTab =
    | 'appearance'
    | 'library'
    | 'browsing'
    | 'viewer'
    | 'performance'
    | 'ecosystem'
    | 'about';

  let {
    config,
    uploadStatus,
    autoAccentHex = null,
    onPreviewTheme,
    onSave,
    onPickFolder,
    onGoogleSignIn,
    onGoogleSignOut,
    onToggleUploadPaused,
    onCacheCleared,
    onClose,
  }: {
    config: GalleryConfig;
    uploadStatus: UploadStatus | null;
    autoAccentHex?: string | null;
    onPreviewTheme: (mode: ThemeMode, accent: AccentId, matchSystem: boolean) => void;
    onSave: (cfg: GalleryConfig) => void;
    onPickFolder: () => Promise<string | null>;
    onGoogleSignIn: (clientId: string, clientSecret: string) => Promise<void> | void;
    onGoogleSignOut: () => void;
    onToggleUploadPaused: (paused: boolean) => void;
    onCacheCleared?: () => void;
    onClose: () => void;
  } = $props();

  let tab = $state<SettingsTab>('appearance');
  const initialSnapshot = (): GalleryConfig => {
    const snap = JSON.parse(JSON.stringify($state.snapshot(config))) as GalleryConfig;
    if (snap.match_system_theme === undefined) snap.match_system_theme = false;
    if (snap.show_memory_strip === undefined) snap.show_memory_strip = true;
    return snap;
  };
  let draft = $state<GalleryConfig>(initialSnapshot());
  let cacheStats = $state<ThumbCacheStats | null>(null);
  let clearingCache = $state(false);
  let ecoStatus = $state<EcosystemStatus | null>(null);
  let checkingEco = $state(false);
  let signingIn = $state(false);

  async function handleGoogleSignIn() {
    signingIn = true;
    try {
      await onGoogleSignIn(draft.google_client_id, draft.google_client_secret);
    } finally {
      signingIn = false;
    }
  }

  const normalizedAccentId = $derived(findAccent(draft.accent_id, autoAccentHex, draft.theme_mode === 'light').id);

  function preview() {
    onPreviewTheme(draft.theme_mode, draft.accent_id, draft.match_system_theme);
  }

  function pickTheme(mode: ThemeMode) {
    draft.theme_mode = mode;
    if (draft.match_system_theme && mode === 'light') {
      draft.match_system_theme = false;
    }
    preview();
  }

  function pickAccent(accent: AccentId) {
    draft.accent_id = accent;
    preview();
  }

  async function addRootFolder() {
    const picked = await onPickFolder();
    if (picked && !draft.root_folders.includes(picked)) {
      draft.root_folders = [...draft.root_folders, picked];
    }
  }

  async function addRecentsFolder() {
    const picked = await onPickFolder();
    if (picked && !draft.phone_recents_folders.includes(picked)) {
      draft.phone_recents_folders = [...draft.phone_recents_folders, picked];
    }
  }

  async function addUploadFolder() {
    const picked = await onPickFolder();
    if (picked && !draft.upload_watch_folders.includes(picked)) {
      draft.upload_watch_folders = [...draft.upload_watch_folders, picked];
    }
  }

  async function refreshCacheStats() {
    try {
      cacheStats = await invoke<ThumbCacheStats>('get_thumb_cache_stats');
    } catch {}
  }

  async function handleClearCache() {
    clearingCache = true;
    try {
      cacheStats = await invoke<ThumbCacheStats>('clear_thumb_cache');
      onCacheCleared?.();
    } catch {} finally {
      clearingCache = false;
    }
  }

  async function refreshEcoStatus() {
    checkingEco = true;
    try {
      ecoStatus = await invoke<EcosystemStatus>('get_ecosystem_status');
    } catch {} finally {
      checkingEco = false;
    }
  }

  function cancelAndClose() {
    onPreviewTheme(config.theme_mode, config.accent_id, config.match_system_theme ?? false);
    onClose();
  }

  onMount(() => {
    refreshCacheStats();
    refreshEcoStatus();
  });

  const tabs: { id: SettingsTab; label: string }[] = [
    { id: 'appearance', label: 'Appearance' },
    { id: 'library', label: 'Library & Folders' },
    { id: 'browsing', label: 'Browsing' },
    { id: 'viewer', label: 'Viewer & Video' },
    { id: 'performance', label: 'Clipboard & Performance' },
    { id: 'ecosystem', label: 'Ecosystem & Sync' },
    { id: 'about', label: 'About' },
  ];

  const views: { id: ViewMode; label: string }[] = [
    { id: 'grid', label: 'Grid' },
    { id: 'list', label: 'List' },
    { id: 'folders', label: 'Folders' },
  ];

  const sortOptions: { id: SortOrder; label: string }[] = [
    { id: 'newest', label: 'Newest first' },
    { id: 'oldest', label: 'Oldest first' },
    { id: 'name_asc', label: 'Name (A–Z)' },
    { id: 'name_desc', label: 'Name (Z–A)' },
    { id: 'size_desc', label: 'Largest first' },
  ];

  const players: { id: VideoPlayerPref; label: string; hint: string }[] = [
    { id: 'mpv', label: 'mpv', hint: 'Recommended for HEVC / AV1 / 4K' },
    { id: 'vlc', label: 'VLC', hint: 'Broad codec support' },
    { id: 'system', label: 'System default', hint: 'Uses xdg-open' },
  ];

  const copyModes: { id: ClipboardCopyMode; label: string; hint: string }[] = [
    { id: 'smart', label: 'Smart', hint: 'Images copy pixels; videos & SVGs copy file URI' },
    { id: 'image', label: 'Image pixels', hint: 'Paste directly into chat & editors (videos copy URI)' },
    { id: 'uri', label: 'File path / URI', hint: 'Paste files directly into Dolphin & file managers' },
  ];
</script>

<div class="overlay" role="dialog" aria-modal="true" aria-label="Settings">
  <div class="modal">
    <aside class="settings-nav">
      <div class="nav-title">
        <h2>Settings</h2>
        <span class="sub-fr">Paramètres</span>
      </div>
      <nav>
        {#each tabs as t (t.id)}
          <button
            class={tab === t.id ? 'nav-item active' : 'nav-item'}
            onclick={() => (tab = t.id)}
          >
            {t.label}
          </button>
        {/each}
      </nav>
      <div class="ver">Ecosystem Gallery 1.9.0<br /><span>Ctrl+, toggle · Esc close</span></div>
    </aside>

    <main class="settings-pane">
      <header class="pane-head">
        <h3>{tabs.find((t) => t.id === tab)?.label}</h3>
        <button class="circle-btn" onclick={cancelAndClose} aria-label="Close">✕</button>
      </header>

      <div class="pane-body">
        {#if tab === 'appearance'}
          <div class="switch-row">
            <div>
              <strong>Match System</strong>
              <div class="hint">Follow KDE Plasma light / dark preference automatically</div>
            </div>
            <label class="toggle-switch">
              <input
                type="checkbox"
                bind:checked={draft.match_system_theme}
                onchange={preview}
              />
              <span class="toggle-track"></span>
            </label>
          </div>

          <div class="sec-label" style="margin-top: 16px;">THEME LIBRARY — LIGHT &amp; 12 DARK STYLES</div>
          <div class="theme-grid">
            {#each THEMES as th (th.id)}
              <button
                class={draft.theme_mode === th.id ? 'theme-card active' : 'theme-card'}
                onclick={() => pickTheme(th.id)}
                title={th.label}
              >
                <div class="mini-win" style={`background:${th.bg}; border-color:${draft.theme_mode === th.id ? 'var(--accent)' : th.border};`}>
                  <div class="mini-side" style={`background:${th.sidebarBg}; border-right:1px solid ${th.border};`}>
                    <span class="mini-line" style={`background:${th.textMuted}; opacity:0.65;`}></span>
                    <span class="mini-line" style={`background:${th.textMuted}; opacity:0.35;`}></span>
                    <span class="mini-line" style={`background:${th.textMuted}; opacity:0.25;`}></span>
                  </div>
                  <div class="mini-main">
                    <span class="mini-pill" style={`background:${draft.theme_mode === th.id ? 'var(--accent)' : th.previewAccent};`}></span>
                    <span class="mini-bar" style={`background:${th.textMuted}; opacity:0.35;`}></span>
                    <span class="mini-dots">
                      <i style={`background:${th.surface2};`}></i>
                      <i style={`background:${th.surface2};`}></i>
                      <i style={`background:${th.surface2};`}></i>
                    </span>
                  </div>
                </div>
                <span class="theme-label">{th.label}</span>
              </button>
            {/each}
          </div>

          <div class="sec-label" style="margin-top: 20px;">ACCENT COLOR — AUTO + 17 CURATED SWATCHES</div>
          <div class="swatch-row">
            <button
              class={draft.accent_id === 'auto' ? 'swatch auto active' : 'swatch auto'}
              title="Auto (System / Ecosystem sync)"
              aria-label="Auto"
              onclick={() => pickAccent('auto')}
            >
              <span>A</span>
            </button>
            {#each ACCENTS as a (a.id)}
              <button
                class={normalizedAccentId === a.id && draft.accent_id !== 'auto' ? 'swatch active' : 'swatch'}
                style={`background:${a.color};`}
                title={a.label}
                aria-label={a.label}
                onclick={() => pickAccent(a.id)}
              ></button>
            {/each}
          </div>

        {:else if tab === 'library'}
          <div class="row-between">
            <span class="sec-label" style="margin:0;">WATCH / SCAN FOLDERS</span>
            <button class="pill-btn primary" onclick={addRootFolder}>+ Add Folder</button>
          </div>
          <p class="hint">Native folder picker with automatic <code>kdialog</code> fallback on KDE Wayland.</p>
          <div class="folder-list">
            {#if draft.root_folders.length === 0}
              <div class="hint">No folders configured yet.</div>
            {/if}
            {#each draft.root_folders as f (f)}
              <div class="folder-row">
                <span class="folder-path" title={f}>{f}</span>
                <button
                  class="pill-btn"
                  onclick={() => (draft.root_folders = draft.root_folders.filter((x) => x !== f))}
                >Remove</button>
              </div>
            {/each}
          </div>

          <div class="sec-label" style="margin-top: 18px;">SCANNING BEHAVIOR</div>
          <div class="toggle-list">
            <div class="switch-row">
              <div>
                <strong>Recursive scan</strong>
                <div class="hint">Index images and videos inside nested subfolders</div>
              </div>
              <label class="toggle-switch">
                <input type="checkbox" bind:checked={draft.recursive_scan} />
                <span class="toggle-track"></span>
              </label>
            </div>
            <div class="switch-row">
              <div>
                <strong>Show hidden files</strong>
                <div class="hint">Include files and directories starting with a dot (<code>.</code>)</div>
              </div>
              <label class="toggle-switch">
                <input type="checkbox" bind:checked={draft.show_hidden_files} />
                <span class="toggle-track"></span>
              </label>
            </div>
          </div>

        {:else if tab === 'browsing'}
          <div class="two-col">
            <div>
              <div class="sec-label">DEFAULT VIEW</div>
              <div class="seg-pill">
                {#each views as v (v.id)}
                  <button
                    class={draft.default_view === v.id ? 'seg-item active' : 'seg-item'}
                    onclick={() => (draft.default_view = v.id)}
                  >{v.label}</button>
                {/each}
              </div>
            </div>
            <div>
              <div class="sec-label">SORT ORDER</div>
              <select class="select-input" bind:value={draft.sort_order}>
                {#each sortOptions as s (s.id)}
                  <option value={s.id}>{s.label}</option>
                {/each}
              </select>
            </div>
          </div>

          <div class="sec-label" style="margin-top: 18px;">THUMBNAIL SIZE &amp; DENSITY</div>
          <div class="two-col">
            <div class="seg-pill">
              <button
                class={draft.thumbnail_size === 'normal' ? 'seg-item active' : 'seg-item'}
                onclick={() => (draft.thumbnail_size = 'normal')}
              >Normal (128px)</button>
              <button
                class={draft.thumbnail_size === 'large' ? 'seg-item active' : 'seg-item'}
                onclick={() => (draft.thumbnail_size = 'large')}
              >Large (256px)</button>
            </div>
            <label class="slider-row">
              <span>{draft.grid_cell_px} px</span>
              <input type="range" min="120" max="320" step="10" bind:value={draft.grid_cell_px} />
            </label>
          </div>

          <div class="sec-label" style="margin-top: 18px;">TOOLBAR CONTROLS</div>
          <div class="toggle-grid">
            <div class="switch-row compact">
              <span>Search box</span>
              <label class="toggle-switch">
                <input type="checkbox" bind:checked={draft.toolbar.show_search} />
                <span class="toggle-track"></span>
              </label>
            </div>
            <div class="switch-row compact">
              <span>View switcher</span>
              <label class="toggle-switch">
                <input type="checkbox" bind:checked={draft.toolbar.show_view_switcher} />
                <span class="toggle-track"></span>
              </label>
            </div>
            <div class="switch-row compact">
              <span>Time grouping pill</span>
              <label class="toggle-switch">
                <input type="checkbox" bind:checked={draft.toolbar.show_favorites_filter} />
                <span class="toggle-track"></span>
              </label>
            </div>
            <div class="switch-row compact">
              <span>Zoom − / + control</span>
              <label class="toggle-switch">
                <input type="checkbox" bind:checked={draft.toolbar.show_duplicates} />
                <span class="toggle-track"></span>
              </label>
            </div>
            <div class="switch-row compact">
              <span>Refresh button</span>
              <label class="toggle-switch">
                <input type="checkbox" bind:checked={draft.toolbar.show_refresh} />
                <span class="toggle-track"></span>
              </label>
            </div>
            <div class="switch-row compact">
              <span>Upload status badge</span>
              <label class="toggle-switch">
                <input type="checkbox" bind:checked={draft.toolbar.show_upload_status} />
                <span class="toggle-track"></span>
              </label>
            </div>
            <div class="switch-row compact">
              <span>Memory Strip (On This Day)</span>
              <label class="toggle-switch">
                <input type="checkbox" bind:checked={draft.show_memory_strip} />
                <span class="toggle-track"></span>
              </label>
            </div>
          </div>

        {:else if tab === 'viewer'}
          <div class="sec-label">VIDEO PLAYBACK</div>
          <div class="toggle-list">
            <div class="switch-row">
              <div>
                <strong>Autoplay videos</strong>
                <div class="hint">Start playing immediately when opening a video in the lightbox</div>
              </div>
              <label class="toggle-switch">
                <input type="checkbox" bind:checked={draft.video_autoplay} />
                <span class="toggle-track"></span>
              </label>
            </div>
            <div class="switch-row">
              <div>
                <strong>Mute by default</strong>
                <div class="hint">Keep audio muted until toggled with <code>M</code> or volume control</div>
              </div>
              <label class="toggle-switch">
                <input type="checkbox" bind:checked={draft.video_mute_default} />
                <span class="toggle-track"></span>
              </label>
            </div>
            <div class="switch-row">
              <div>
                <strong>Loop playback</strong>
                <div class="hint">Restart videos automatically when they finish</div>
              </div>
              <label class="toggle-switch">
                <input type="checkbox" bind:checked={draft.video_loop} />
                <span class="toggle-track"></span>
              </label>
            </div>
            <div class="switch-row">
              <div>
                <strong>Generate video thumbnails</strong>
                <div class="hint">Skips black intro frames via <code>ffmpegthumbnailer</code> / <code>ffmpeg</code></div>
              </div>
              <label class="toggle-switch">
                <input type="checkbox" bind:checked={draft.generate_video_thumbnails} />
                <span class="toggle-track"></span>
              </label>
            </div>
            <div class="switch-row">
              <div>
                <strong>Auto-open heavy videos (AV1 / HEVC / &gt;1080p) in mpv</strong>
                <div class="hint">Launches your external player smoothly with zero frame drops instead of stalling WebKitGTK on <code>nouveau</code></div>
              </div>
              <label class="toggle-switch">
                <input type="checkbox" bind:checked={draft.auto_open_heavy_videos_in_mpv} />
                <span class="toggle-track"></span>
              </label>
            </div>
          </div>

          <div class="sec-label" style="margin-top: 18px;">PREFERRED EXTERNAL PLAYER</div>
          <div class="radio-cards">
            {#each players as p (p.id)}
              <button
                class={draft.preferred_video_player === p.id ? 'radio-card active' : 'radio-card'}
                onclick={() => (draft.preferred_video_player = p.id)}
              >
                <strong>{p.label}</strong>
                <span>{p.hint}</span>
              </button>
            {/each}
          </div>

          <div class="sec-label" style="margin-top: 18px;">KEYBOARD SHORTCUTS</div>
          <div class="shortcuts">
            <div><kbd>Ctrl</kbd>+<kbd>K</kbd> Command Palette</div>
            <div><kbd>/</kbd> Focus Smart Search</div>
            <div><kbd>←</kbd> <kbd>→</kbd> Navigate / Seek ±5s</div>
            <div><kbd>Shift</kbd>+<kbd>←</kbd>/<kbd>→</kbd> Seek ±15s</div>
            <div><kbd>Space</kbd> Play / Pause video</div>
            <div><kbd>V</kbd> Side-by-side Compare</div>
            <div><kbd>E</kbd> Quick Edit &amp; Strip EXIF</div>
            <div><kbd>F</kbd> Toggle Favorite</div>
            <div><kbd>I</kbd> Toggle Info panel</div>
            <div><kbd>M</kbd> Mute / Unmute</div>
            <div><kbd>O</kbd> Open in mpv / external</div>
            <div><kbd>Shift</kbd>+<kbd>C</kbd> TV Ambient Slideshow</div>
            <div><kbd>Ctrl</kbd>+<kbd>C</kbd> Copy (Wayland fast path)</div>
            <div><kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>C</kbd> Copy file URI</div>
            <div><kbd>C</kbd> Cast to Android TV</div>
            <div><kbd>Del</kbd> Move to Trash</div>
            <div><kbd>Ctrl</kbd>+<kbd>,</kbd> Settings · <kbd>Esc</kbd> Close</div>
          </div>

        {:else if tab === 'performance'}
          <div class="sec-label">COPY MODE ON CTRL+C</div>
          <div class="radio-cards">
            {#each copyModes as m (m.id)}
              <button
                class={draft.clipboard_copy_mode === m.id ? 'radio-card active' : 'radio-card'}
                onclick={() => (draft.clipboard_copy_mode = m.id)}
              >
                <strong>{m.label}</strong>
                <span>{m.hint}</span>
              </button>
            {/each}
          </div>
          <p class="hint" style="margin-top: 8px;">
            Uses non-blocking Wayland <code>wl-copy</code>. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>C</kbd> anytime to copy a file URI (<code>text/uri-list</code>) for Dolphin.
          </p>

          <div class="sec-label" style="margin-top: 18px;">THUMBNAIL CACHE</div>
          <div class="status-box">
            <div>
              <strong>{cacheStats ? formatBytes(cacheStats.total_bytes) : 'Calculating…'}</strong>
              <div class="hint" style="margin:0;">
                {cacheStats ? `${cacheStats.file_count} cached files · ${cacheStats.cache_dir}` : ''}
              </div>
            </div>
            <button class="pill-btn" disabled={clearingCache} onclick={handleClearCache}>
              {clearingCache ? 'Clearing…' : 'Clear Cache'}
            </button>
          </div>
          <label class="slider-row" style="margin-top: 12px;">
            <span>Cache limit: <strong>{draft.thumb_cache_limit_mb} MB</strong></span>
            <input type="range" min="128" max="4096" step="128" bind:value={draft.thumb_cache_limit_mb} />
          </label>

          <div class="sec-label" style="margin-top: 18px;">BACKGROUND WORKERS</div>
          <label class="slider-row">
            <span>Max scan workers: <strong>{draft.max_workers}</strong></span>
            <input type="range" min="1" max="8" step="1" bind:value={draft.max_workers} />
          </label>
          <p class="hint">Lower values keep laptop thermals and idle CPU low during large scans.</p>

        {:else if tab === 'ecosystem'}
          <div class="row-between">
            <span class="sec-label" style="margin:0;">UNIX SOCKET STATUS</span>
            <button class="pill-btn" disabled={checkingEco} onclick={refreshEcoStatus}>
              {checkingEco ? 'Checking…' : 'Refresh'}
            </button>
          </div>
          <div class="status-box stack">
            <div class="row-between" style="margin:0;">
              <div>
                <strong>Gallery IPC Socket</strong>
                <div class="hint mono" style="margin:0;">{ecoStatus?.gallery_socket_path ?? '/run/user/$UID/ecosystem-gallery.sock'}</div>
              </div>
              <span class={ecoStatus?.gallery_socket_active ? 'badge ok' : 'badge off'}>
                {ecoStatus?.gallery_socket_active ? 'Listening' : 'Offline'}
              </span>
            </div>
            <div class="row-between" style="margin:0;">
              <div>
                <strong>Ecosystem PC Hub</strong>
                <div class="hint mono" style="margin:0;">{ecoStatus?.pc_hub_socket_path ?? '~/.config/ecosystem-pc/ipc.sock'}</div>
              </div>
              <span class={ecoStatus?.pc_hub_connected ? 'badge ok' : 'badge off'}>
                {ecoStatus?.pc_hub_connected ? 'Connected' : 'Not running'}
              </span>
            </div>
          </div>

          <div class="switch-row" style="margin-top: 12px;">
            <div>
              <strong>Sync theme with Ecosystem PC Hub</strong>
              <div class="hint">Follow light / dark &amp; accent updates broadcast over Unix IPC</div>
            </div>
            <label class="toggle-switch">
              <input type="checkbox" bind:checked={draft.sync_theme_with_pc} />
              <span class="toggle-track"></span>
            </label>
          </div>

          <div class="row-between" style="margin-top: 16px;">
            <span class="sec-label" style="margin:0;">PHONE RECENTS FOLDERS</span>
            <button class="pill-btn" onclick={addRecentsFolder}>+ Add Folder</button>
          </div>
          <div class="folder-list">
            {#each draft.phone_recents_folders as f (f)}
              <div class="folder-row">
                <span class="folder-path" title={f}>{f}</span>
                <button
                  class="pill-btn"
                  onclick={() => (draft.phone_recents_folders = draft.phone_recents_folders.filter((x) => x !== f))}
                >Remove</button>
              </div>
            {/each}
          </div>

          <div class="divider"></div>

          <div class="row-between">
            <span class="sec-label" style="margin:0;">GOOGLE PHOTOS AUTO-UPLOAD</span>
            {#if uploadStatus}
              <span class="status-pill">
                {uploadStatus.signed_in
                  ? uploadStatus.paused ? 'Paused' : uploadStatus.active ? 'Uploading…' : 'Ready'
                  : 'Signed out'}
                · {uploadStatus.uploaded_count} uploaded · {uploadStatus.queue_count} queued
              </span>
            {/if}
          </div>
          <p class="hint">
            OAuth 2.0 loopback PKCE (<code>photoslibrary.appendonly</code>), tokens stored in KWallet / Secret Service.
            {#if uploadStatus?.last_synced_at}
              Last synced: {formatDate(uploadStatus.last_synced_at)}.
            {/if}
          </p>
          <div class="inputs">
            <input type="text" placeholder="OAuth Desktop Client ID" bind:value={draft.google_client_id} />
            <input type="password" placeholder="OAuth Client Secret (required for Google Desktop)" bind:value={draft.google_client_secret} />
          </div>
          {#if draft.google_client_id.trim().endsWith('.apps.googleusercontent.com') && !draft.google_client_secret.trim()}
            <p class="warn-hint">
              Google Cloud Desktop OAuth clients require the Client Secret even with PKCE. Paste it above before signing in.
            </p>
          {/if}
          <div class="btn-row">
            <button class="pill-btn primary" disabled={signingIn} onclick={handleGoogleSignIn}>
              {signingIn
                ? 'Waiting for browser…'
                : uploadStatus?.signed_in
                  ? 'Reconnect Google'
                  : 'Sign in with Google'}
            </button>
            {#if uploadStatus?.signed_in}
              <button class="pill-btn" onclick={() => onToggleUploadPaused(!uploadStatus.paused)}>
                {uploadStatus.paused ? 'Resume' : 'Pause'}
              </button>
              <button class="pill-btn" onclick={onGoogleSignOut}>Sign out</button>
            {/if}
            <button class="pill-btn" onclick={addUploadFolder}>+ Watch Folder</button>
          </div>
          {#if uploadStatus?.last_error}
            <p class="err">{uploadStatus.last_error}</p>
          {/if}
          <div class="folder-list" style="margin-top: 8px;">
            {#each draft.upload_watch_folders as f (f)}
              <div class="folder-row">
                <span class="folder-path" title={f}>{f}</span>
                <button
                  class="pill-btn"
                  onclick={() => (draft.upload_watch_folders = draft.upload_watch_folders.filter((x) => x !== f))}
                >Remove</button>
              </div>
            {/each}
          </div>

        {:else}
          <div class="about">
            <h4>Ecosystem Gallery 1.9.0</h4>
            <p>
              Native Linux gallery built with Rust, Tauri v2, and Svelte 5. Designed specifically for low idle CPU on
              KDE Plasma Wayland + <code>nouveau</code>: zero blur compositor overhead, Freedesktop thumbnails with
              corrupt-cache healing, token-protected loopback HTTP <code>Range</code> video streaming, non-blocking
              <code>wl-copy</code> clipboard integration, safe Trash duplicate cleanup, Ecosystem Unix IPC, and Google
              Photos auto-upload.
            </p>
            <div class="sec-label" style="margin-top: 16px;">SUPPORTED FORMATS</div>
            <div class="formats">
              <span>JPG</span><span>JPEG</span><span>PNG</span><span>GIF</span><span>WEBP</span><span>BMP</span><span>SVG</span>
              <span class="vid">MP4</span><span class="vid">MKV</span><span class="vid">WEBM</span><span class="vid">MOV</span><span class="vid">AVI</span><span class="vid">M4V</span>
            </div>
            <div class="sec-label" style="margin-top: 16px;">CONFIG LOCATION</div>
            <div class="hint mono">~/.config/ecosystem-gallery/config.json</div>
          </div>
        {/if}
      </div>

      <footer class="pane-foot">
        <button class="pill-btn" onclick={cancelAndClose}>Cancel</button>
        <button
          class="pill-btn primary"
          onclick={() => {
            onSave($state.snapshot(draft));
            onClose();
          }}
        >Save Changes</button>
      </footer>
    </main>
  </div>
</div>

<style>
  .overlay {
    position: fixed;
    inset: 0;
    z-index: 150;
    background: rgba(8, 10, 16, 0.68);
    display: grid;
    place-items: center;
    padding: 20px;
  }

  .modal {
    width: min(920px, 100%);
    height: min(670px, 90vh);
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 18px;
    box-shadow: 0 24px 60px rgba(0, 0, 0, 0.34);
    display: grid;
    grid-template-columns: 222px 1fr;
    overflow: hidden;
  }

  .settings-nav {
    background: var(--sidebar-bg);
    border-right: 1px solid var(--border);
    padding: 18px 10px 12px;
    display: flex;
    flex-direction: column;
  }

  .nav-title {
    padding: 0 8px 14px;
    display: flex;
    align-items: baseline;
    gap: 8px;
  }

  .nav-title h2 {
    margin: 0;
    font-size: 16px;
    font-weight: 800;
  }

  .sub-fr {
    font-size: 11px;
    color: var(--text-muted);
    font-weight: 600;
  }

  nav {
    display: flex;
    flex-direction: column;
    gap: 2px;
    flex: 1;
  }

  .nav-item {
    border: 0;
    background: transparent;
    color: var(--text);
    text-align: left;
    padding: 8px 10px;
    border-radius: 9px;
    font-size: 13px;
    font-weight: 600;
  }

  .nav-item:hover {
    background: var(--surface-2);
  }

  .nav-item.active {
    background: var(--accent-soft);
    color: var(--accent);
  }

  .ver {
    font-size: 11px;
    color: var(--text-muted);
    padding: 8px 10px 0;
    line-height: 1.45;
  }

  .ver span {
    opacity: 0.8;
  }

  .settings-pane {
    display: flex;
    flex-direction: column;
    min-height: 0;
  }

  .pane-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 14px 20px 12px;
    border-bottom: 1px solid var(--border);
  }

  .pane-head h3 {
    margin: 0;
    font-size: 17px;
    font-weight: 800;
  }

  .pane-body {
    flex: 1;
    overflow-y: auto;
    padding: 16px 20px 22px;
  }

  .pane-foot {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    padding: 12px 20px;
    border-top: 1px solid var(--border);
  }

  .sec-label {
    font-size: 10px;
    font-weight: 800;
    letter-spacing: 0.06em;
    color: var(--text-muted);
    margin: 0 0 8px;
  }

  .switch-row {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
    padding: 10px 12px;
    border-radius: 12px;
    background: var(--surface);
    border: 1px solid var(--border);
    font-size: 13px;
  }

  .switch-row.compact {
    padding: 8px 12px;
    font-weight: 600;
  }

  .toggle-list {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .toggle-grid {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px;
  }

  .hint {
    font-size: 12px;
    color: var(--text-muted);
    margin: 2px 0 6px;
  }

  .mono {
    font-family: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
    font-size: 11px;
    word-break: break-all;
  }

  .theme-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(112px, 1fr));
    gap: 10px;
  }

  .theme-card {
    border: 0;
    background: transparent;
    padding: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
  }

  .mini-win {
    width: 100%;
    height: 58px;
    border-radius: 10px;
    border: 2px solid var(--border);
    display: grid;
    grid-template-columns: 32% 1fr;
    overflow: hidden;
  }

  .theme-card.active .mini-win {
    box-shadow: 0 0 0 2px var(--accent);
  }

  .theme-card:hover:not(.active) .mini-win {
    transform: translateY(-1px);
  }

  .mini-side {
    padding: 8px 5px;
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .mini-line {
    height: 4px;
    border-radius: 2px;
  }

  .mini-main {
    padding: 9px 7px;
    display: flex;
    flex-direction: column;
    gap: 5px;
    justify-content: center;
  }

  .mini-pill {
    width: 58%;
    height: 7px;
    border-radius: 4px;
  }

  .mini-bar {
    width: 84%;
    height: 4px;
    border-radius: 2px;
  }

  .mini-dots {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 3px;
    margin-top: 2px;
  }

  .mini-dots i {
    height: 11px;
    border-radius: 3px;
    display: block;
  }

  .theme-label {
    font-size: 11px;
    font-weight: 600;
    color: var(--text-muted);
  }

  .theme-card.active .theme-label {
    color: var(--text);
    font-weight: 700;
  }

  .swatch-row {
    display: flex;
    flex-wrap: wrap;
    gap: 9px;
    align-items: center;
  }

  .swatch {
    width: 26px;
    height: 26px;
    border-radius: 999px;
    border: 2px solid transparent;
    padding: 0;
  }

  .swatch.auto {
    background: conic-gradient(#2563eb, #8b5cf6, #ec4899, #f97316, #10b981, #2563eb);
    color: #ffffff;
    display: grid;
    place-items: center;
    font-size: 11px;
    font-weight: 900;
    text-shadow: 0 1px 2px rgba(0, 0, 0, 0.7);
  }

  .swatch.active {
    box-shadow: 0 0 0 2px var(--bg), 0 0 0 4px var(--text);
    transform: scale(1.06);
  }

  .two-col {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 14px;
    align-items: center;
  }

  .select-input {
    width: 100%;
    padding: 7px 10px;
    border-radius: 10px;
    border: 1px solid var(--border);
    background: var(--surface);
    font-size: 13px;
    font-weight: 600;
  }

  .row-between {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin-bottom: 10px;
  }

  .folder-list {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .folder-row {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 8px;
    padding: 8px 10px;
    border-radius: 10px;
    background: var(--surface);
    border: 1px solid var(--border);
    font-size: 12px;
  }

  .folder-path {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .slider-row {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
    font-size: 13px;
  }

  .slider-row input[type='range'] {
    flex: 1;
    max-width: 240px;
    accent-color: var(--accent);
  }

  .radio-cards {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 8px;
  }

  .radio-card {
    text-align: left;
    padding: 10px 12px;
    border-radius: 12px;
    border: 1px solid var(--border);
    background: var(--surface);
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .radio-card strong {
    font-size: 13px;
  }

  .radio-card span {
    font-size: 11px;
    color: var(--text-muted);
    line-height: 1.3;
  }

  .radio-card.active {
    border-color: var(--accent);
    background: var(--accent-soft);
  }

  .status-box {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 12px;
    border-radius: 12px;
    background: var(--surface);
    border: 1px solid var(--border);
    font-size: 13px;
  }

  .status-box.stack {
    flex-direction: column;
    align-items: stretch;
    gap: 8px;
  }

  .badge {
    font-size: 11px;
    font-weight: 800;
    padding: 3px 9px;
    border-radius: 999px;
    white-space: nowrap;
  }

  .badge.ok {
    background: var(--keep-bg);
    color: var(--keep-ink);
  }

  .badge.off {
    background: var(--surface-2);
    color: var(--text-muted);
  }

  .shortcuts {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px;
    font-size: 12px;
  }

  kbd {
    display: inline-block;
    padding: 1px 6px;
    border-radius: 5px;
    background: var(--surface);
    border: 1px solid var(--border);
    font-family: inherit;
    font-size: 11px;
    font-weight: 800;
  }

  .divider {
    height: 1px;
    background: var(--border);
    margin: 18px 0 14px;
  }

  .inputs {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px;
    margin-bottom: 10px;
  }

  .inputs input {
    padding: 8px 10px;
    border-radius: 10px;
    border: 1px solid var(--border);
    background: var(--surface);
    font-size: 13px;
  }

  .btn-row {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .status-pill {
    font-size: 11px;
    font-weight: 700;
    padding: 3px 9px;
    border-radius: 999px;
    background: var(--accent-soft);
    color: var(--accent);
  }

  .warn-hint {
    margin: 0 0 10px;
    padding: 8px 10px;
    border-radius: 9px;
    border: 1px solid color-mix(in srgb, #d97706 45%, transparent);
    background: color-mix(in srgb, #d97706 12%, transparent);
    color: var(--text);
    font-size: 12px;
    line-height: 1.4;
  }

  .err {
    color: var(--remove-ink);
    font-size: 12px;
    margin-top: 10px;
    padding: 9px 12px;
    border-radius: 10px;
    border: 1px solid color-mix(in srgb, var(--remove-ink) 40%, transparent);
    background: color-mix(in srgb, var(--remove-ink) 10%, transparent);
    line-height: 1.45;
    word-break: break-word;
  }

  .about h4 {
    margin: 0 0 8px;
    font-size: 16px;
    font-weight: 800;
  }

  .about p {
    font-size: 13px;
    line-height: 1.55;
    color: var(--text-muted);
    margin: 0;
  }

  .formats {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .formats span {
    padding: 4px 10px;
    border-radius: 999px;
    background: var(--surface);
    border: 1px solid var(--border);
    font-size: 11px;
    font-weight: 800;
  }

  .formats span.vid {
    background: var(--accent-soft);
    color: var(--accent);
    border-color: transparent;
  }

  code {
    font-family: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
    font-size: 11px;
    background: var(--surface-2);
    padding: 1px 4px;
    border-radius: 4px;
  }
</style>
