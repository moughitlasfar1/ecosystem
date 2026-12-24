<script lang="ts">
  import { ACCENTS, THEMES } from '../lib/theme';
  import { formatDate, type AccentId, type GalleryConfig, type ThemeMode, type UploadStatus } from '../lib/types';

  type SettingsTab = 'appearance' | 'library' | 'browsing' | 'viewer' | 'photos' | 'about';

  let {
    config,
    uploadStatus,
    onPreviewTheme,
    onSave,
    onPickFolder,
    onGoogleSignIn,
    onGoogleSignOut,
    onToggleUploadPaused,
    onClose,
  }: {
    config: GalleryConfig;
    uploadStatus: UploadStatus | null;
    onPreviewTheme: (mode: ThemeMode, accent: AccentId) => void;
    onSave: (cfg: GalleryConfig) => void;
    onPickFolder: () => Promise<string | null>;
    onGoogleSignIn: () => void;
    onGoogleSignOut: () => void;
    onToggleUploadPaused: (paused: boolean) => void;
    onClose: () => void;
  } = $props();

  let tab = $state<SettingsTab>('appearance');
  // Snapshot initial config intentionally for modal editing with Cancel/Save
  const initialSnapshot = (): GalleryConfig => structuredClone(config);
  let draft = $state<GalleryConfig>(initialSnapshot());

  function pickTheme(mode: ThemeMode) {
    draft.theme_mode = mode;
    onPreviewTheme(draft.theme_mode, draft.accent_id);
  }

  function pickAccent(accent: AccentId) {
    draft.accent_id = accent;
    onPreviewTheme(draft.theme_mode, draft.accent_id);
  }

  async function addRootFolder() {
    const picked = await onPickFolder();
    if (picked && !draft.root_folders.includes(picked)) {
      draft.root_folders = [...draft.root_folders, picked];
    }
  }

  async function addUploadFolder() {
    const picked = await onPickFolder();
    if (picked && !draft.upload_watch_folders.includes(picked)) {
      draft.upload_watch_folders = [...draft.upload_watch_folders, picked];
    }
  }

  const tabs: { id: SettingsTab; label: string }[] = [
    { id: 'appearance', label: 'Appearance' },
    { id: 'library', label: 'Library' },
    { id: 'browsing', label: 'Browsing' },
    { id: 'viewer', label: 'Viewer' },
    { id: 'photos', label: 'Google Photos' },
    { id: 'about', label: 'About' },
  ];
</script>

<div class="backdrop" role="dialog" aria-modal="true" aria-label="Settings">
  <div class="modal">
    <aside class="settings-nav">
      <h2>Settings</h2>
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
      <div class="ver">Ecosystem Gallery 1.9.0</div>
    </aside>

    <main class="settings-pane">
      <header class="pane-head">
        <h3>{tabs.find((t) => t.id === tab)?.label}</h3>
        <button class="circle-btn" onclick={onClose} aria-label="Close">✕</button>
      </header>

      <div class="pane-body">
        {#if tab === 'appearance'}
          <div class="sec-label">THEME</div>
          <label class="switch-row">
            <div>
              <strong>Match PC Hub</strong>
              <div class="hint">Sync light or dark mode with Ecosystem PC Hub</div>
            </div>
            <input type="checkbox" bind:checked={draft.sync_theme_with_pc} />
          </label>

          <div class="theme-grid">
            {#each THEMES as th (th.id)}
              <button
                class={draft.theme_mode === th.id ? 'theme-card active' : 'theme-card'}
                onclick={() => pickTheme(th.id)}
              >
                <div class="mini-win" style={`background:${th.mainBg}; border-color:${th.hairline};`}>
                  <div class="mini-side" style={`background:${th.sidebarBg};`}>
                    <span class="mini-line" style={`background:${th.inkMuted}; opacity:0.55;`}></span>
                    <span class="mini-line" style={`background:${th.inkMuted}; opacity:0.35;`}></span>
                    <span class="mini-line" style={`background:${th.inkMuted}; opacity:0.35;`}></span>
                  </div>
                  <div class="mini-main">
                    <span class="mini-pill" style={`background:${th.previewAccent};`}></span>
                    <span class="mini-bar" style={`background:${th.inkMuted}; opacity:0.3;`}></span>
                  </div>
                </div>
                <span class="theme-label">{th.label}</span>
              </button>
            {/each}
          </div>

          <div class="sec-label" style="margin-top: 18px;">ACCENT COLOUR</div>
          <div class="swatch-row">
            {#each ACCENTS as a (a.id)}
              <button
                class={draft.accent_id === a.id ? 'swatch active' : 'swatch'}
                style={`background:${a.color};`}
                title={a.label}
                aria-label={a.label}
                onclick={() => pickAccent(a.id)}
              ></button>
            {/each}
          </div>
        {:else if tab === 'library'}
          <div class="row-between">
            <span class="sec-label" style="margin:0;">WATCHED FOLDERS</span>
            <button class="pill-btn primary" onclick={addRootFolder}>+ Add Folder</button>
          </div>
          <div class="folder-list">
            {#each draft.root_folders as f}
              <div class="folder-row">
                <span>{f}</span>
                <button
                  class="pill-btn"
                  onclick={() => (draft.root_folders = draft.root_folders.filter((x) => x !== f))}
                >Remove</button>
              </div>
            {/each}
          </div>
          <div class="sec-label" style="margin-top: 16px;">PHONE RECENTS FOLDERS</div>
          <div class="folder-list">
            {#each draft.phone_recents_folders as f}
              <div class="folder-row"><span>{f}</span></div>
            {/each}
          </div>
        {:else if tab === 'browsing'}
          <div class="sec-label">GRID DENSITY</div>
          <label class="slider-row">
            <span>Thumbnail size ({draft.grid_cell_px} px)</span>
            <input type="range" min="120" max="320" step="10" bind:value={draft.grid_cell_px} />
          </label>
          <div class="sec-label" style="margin-top: 16px;">CUSTOMIZABLE TOOLBAR</div>
          <div class="checks">
            <label><input type="checkbox" bind:checked={draft.toolbar.show_search} /> Search box</label>
            <label><input type="checkbox" bind:checked={draft.toolbar.show_view_switcher} /> View switcher (Grid / List / Folders)</label>
            <label><input type="checkbox" bind:checked={draft.toolbar.show_favorites_filter} /> Time grouping (Years / Months / Days)</label>
            <label><input type="checkbox" bind:checked={draft.toolbar.show_duplicates} /> Zoom / density control</label>
            <label><input type="checkbox" bind:checked={draft.toolbar.show_refresh} /> Refresh button</label>
            <label><input type="checkbox" bind:checked={draft.toolbar.show_upload_status} /> Upload status badge</label>
          </div>
        {:else if tab === 'viewer'}
          <div class="sec-label">KEYBOARD SHORTCUTS</div>
          <div class="shortcuts">
            <div><kbd>←</kbd> <kbd>→</kbd> Previous / Next photo</div>
            <div><kbd>F</kbd> Toggle Favorite</div>
            <div><kbd>Esc</kbd> Close viewer or modal</div>
            <div><kbd>Ctrl</kbd> <kbd>,</kbd> Open Settings</div>
            <div><kbd>Ctrl</kbd> <kbd>C</kbd> Copy image to Ecosystem clipboard</div>
            <div><kbd>C</kbd> Cast image to Android TV</div>
            <div><kbd>Del</kbd> Move photo to Trash</div>
            <div><kbd>Alt</kbd> <kbd>←</kbd> / <kbd>→</kbd> Back / Forward history</div>
          </div>
        {:else if tab === 'photos'}
          <div class="row-between">
            <span class="sec-label" style="margin:0;">GOOGLE PHOTOS AUTO-UPLOAD</span>
            {#if uploadStatus}
              <span class="status-pill">
                {uploadStatus.signed_in
                  ? uploadStatus.paused
                    ? 'Paused'
                    : uploadStatus.active
                      ? 'Uploading…'
                      : 'Ready'
                  : 'Signed out'}
                · {uploadStatus.uploaded_count} uploaded · {uploadStatus.queue_count} queued
              </span>
            {/if}
          </div>
          <p class="hint">
            Uses OAuth 2.0 loopback PKCE with scope <code>photoslibrary.appendonly</code>. Refresh tokens are stored in KWallet / Secret Service (never plaintext).
            {#if uploadStatus?.last_synced_at}
              Last synced: {formatDate(uploadStatus.last_synced_at)}.
            {/if}
          </p>
          <div class="inputs">
            <input type="text" placeholder="OAuth Desktop Client ID" bind:value={draft.google_client_id} />
            <input type="password" placeholder="OAuth Client Secret (optional)" bind:value={draft.google_client_secret} />
          </div>
          <div class="btn-row">
            <button class="pill-btn primary" onclick={onGoogleSignIn}>
              {uploadStatus?.signed_in ? 'Reconnect Google' : 'Sign in with Google'}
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
          <div class="folder-list" style="margin-top: 10px;">
            {#each draft.upload_watch_folders as f}
              <div class="folder-row">
                <span>{f}</span>
                <button
                  class="pill-btn"
                  onclick={() => (draft.upload_watch_folders = draft.upload_watch_folders.filter((x) => x !== f))}
                >Remove</button>
              </div>
            {/each}
          </div>
        {:else}
          <div class="about">
            <h4>Ecosystem Gallery</h4>
            <p>Native Linux gallery built in Rust + Tauri v2 + Svelte 5. Zero blur/translucency overhead, Freedesktop thumbnails, safe Trash duplicate cleaner, Ecosystem LAN cast/clipboard IPC, and Google Photos auto-upload.</p>
            <div class="formats">
              <span>JPG</span><span>PNG</span><span>GIF</span><span>WEBP</span><span>BMP</span><span>SVG</span>
            </div>
          </div>
        {/if}
      </div>

      <footer class="pane-foot">
        <button
          class="pill-btn"
          onclick={() => {
            onPreviewTheme(config.theme_mode, config.accent_id);
            onClose();
          }}
        >Cancel</button>
        <button
          class="pill-btn primary"
          onclick={() => {
            onSave(draft);
            onClose();
          }}
        >Save Changes</button>
      </footer>
    </main>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 95;
    background: rgba(10, 12, 18, 0.55);
    display: grid;
    place-items: center;
    padding: 20px;
  }

  .modal {
    width: min(820px, 100%);
    height: min(600px, 88vh);
    background: var(--main-bg);
    border: 1px solid var(--hairline);
    border-radius: 18px;
    box-shadow: 0 24px 60px rgba(0, 0, 0, 0.28);
    display: grid;
    grid-template-columns: 196px 1fr;
    overflow: hidden;
  }

  .settings-nav {
    background: var(--sidebar-bg);
    border-right: 1px solid var(--hairline);
    padding: 18px 10px 12px;
    display: flex;
    flex-direction: column;
  }

  .settings-nav h2 {
    margin: 0 8px 14px;
    font-size: 16px;
    font-weight: 800;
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
    color: var(--ink);
    text-align: left;
    padding: 8px 10px;
    border-radius: 9px;
    font-size: 13px;
    font-weight: 600;
  }

  .nav-item:hover {
    background: var(--surface-alt);
  }

  .nav-item.active {
    background: var(--accent-soft);
    color: var(--accent);
  }

  .ver {
    font-size: 11px;
    color: var(--ink-muted);
    padding: 8px 10px 0;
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
    padding: 14px 20px 10px;
  }

  .pane-head h3 {
    margin: 0;
    font-size: 18px;
    font-weight: 800;
  }

  .pane-body {
    flex: 1;
    overflow: auto;
    padding: 4px 20px 18px;
  }

  .pane-foot {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    padding: 12px 20px;
    border-top: 1px solid var(--hairline);
  }

  .sec-label {
    font-size: 10px;
    font-weight: 800;
    letter-spacing: 0.06em;
    color: var(--ink-muted);
    margin: 4px 0 8px;
  }

  .switch-row {
    display: flex;
    justify-content: space-between;
    align-items: center;
    margin-bottom: 14px;
    font-size: 13px;
  }

  .hint {
    font-size: 12px;
    color: var(--ink-muted);
    margin: 2px 0 10px;
  }

  .theme-grid {
    display: grid;
    grid-template-columns: repeat(5, 1fr);
    gap: 10px;
  }

  .theme-card {
    border: 0;
    background: transparent;
    padding: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 5px;
  }

  .mini-win {
    width: 100%;
    height: 54px;
    border-radius: 10px;
    border: 2px solid var(--hairline);
    display: grid;
    grid-template-columns: 30% 1fr;
    overflow: hidden;
  }

  .theme-card.active .mini-win {
    border-color: var(--accent);
    box-shadow: 0 0 0 2px color-mix(in srgb, var(--accent) 30%, transparent);
  }

  .mini-side {
    padding: 8px 4px;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .mini-line {
    height: 4px;
    border-radius: 2px;
  }

  .mini-main {
    padding: 12px 7px;
    display: flex;
    flex-direction: column;
    gap: 5px;
    justify-content: center;
  }

  .mini-pill {
    width: 60%;
    height: 7px;
    border-radius: 4px;
  }

  .mini-bar {
    width: 82%;
    height: 5px;
    border-radius: 3px;
  }

  .theme-label {
    font-size: 11px;
    font-weight: 600;
    color: var(--ink-muted);
  }

  .theme-card.active .theme-label {
    color: var(--ink);
  }

  .swatch-row {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .swatch {
    width: 24px;
    height: 24px;
    border-radius: 999px;
    border: 2px solid transparent;
    padding: 0;
  }

  .swatch.active {
    box-shadow: 0 0 0 2px var(--main-bg), 0 0 0 4px var(--ink);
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
    border: 1px solid var(--hairline);
    font-size: 12px;
  }

  .slider-row {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
    font-size: 13px;
  }

  .checks {
    display: flex;
    flex-direction: column;
    gap: 8px;
    font-size: 13px;
  }

  .shortcuts {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 10px;
    font-size: 13px;
  }

  kbd {
    display: inline-block;
    padding: 2px 7px;
    border-radius: 6px;
    background: var(--surface);
    border: 1px solid var(--hairline);
    font-family: inherit;
    font-size: 11px;
    font-weight: 800;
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
    border: 1px solid var(--hairline);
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

  .err {
    color: var(--remove-ink);
    font-size: 12px;
    margin-top: 8px;
  }

  .about p {
    font-size: 13px;
    line-height: 1.5;
    color: var(--ink-muted);
  }

  .formats {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-top: 12px;
  }

  .formats span {
    padding: 4px 10px;
    border-radius: 999px;
    background: var(--surface);
    border: 1px solid var(--hairline);
    font-size: 11px;
    font-weight: 800;
  }
</style>
