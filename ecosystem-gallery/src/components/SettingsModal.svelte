<script lang="ts">
  import { ACCENTS } from '../lib/theme';
  import { formatDate, type AccentId, type GalleryConfig, type ThemeMode, type UploadStatus } from '../lib/types';

  let {
    config,
    uploadStatus,
    onSave,
    onPickFolder,
    onGoogleSignIn,
    onGoogleSignOut,
    onToggleUploadPaused,
    onClose,
  }: {
    config: GalleryConfig;
    uploadStatus: UploadStatus | null;
    onSave: (cfg: GalleryConfig) => void;
    onPickFolder: () => Promise<string | null>;
    onGoogleSignIn: () => void;
    onGoogleSignOut: () => void;
    onToggleUploadPaused: (paused: boolean) => void;
    onClose: () => void;
  } = $props();

  let draft = $state<GalleryConfig>(structuredClone(config));
  const themes: { id: ThemeMode; label: string }[] = [
    { id: 'light', label: 'Light' },
    { id: 'graphite', label: 'Graphite' },
    { id: 'midnight', label: 'Midnight' },
    { id: 'pure-black', label: 'Pure Black' },
  ];
  const accents = Object.keys(ACCENTS) as AccentId[];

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
</script>

<div class="backdrop" role="dialog" aria-modal="true" aria-label="Settings">
  <div class="modal">
    <header class="head">
      <h2>Gallery Settings</h2>
      <button class="icon-btn" onclick={onClose}>✕</button>
    </header>

    <div class="body">
      <section class="card">
        <h3>Appearance</h3>
        <div class="row">
          {#each themes as t}
            <button
              class="btn"
              class:btn-active={draft.theme_mode === t.id}
              onclick={() => (draft.theme_mode = t.id)}
            >
              {t.label}
            </button>
          {/each}
        </div>
        <div class="row" style="margin-top: 10px;">
          {#each accents as a}
            <button
              class="btn"
              class:btn-active={draft.accent_id === a}
              onclick={() => (draft.accent_id = a)}
            >
              {ACCENTS[a].label}
            </button>
          {/each}
        </div>
        <label class="check" style="margin-top: 10px;">
          <input type="checkbox" bind:checked={draft.sync_theme_with_pc} />
          Sync theme with Ecosystem PC Hub
        </label>
        <div class="row" style="margin-top: 10px;">
          <label class="field">
            <span>Grid size ({draft.grid_cell_px}px)</span>
            <input type="range" min="130" max="320" step="10" bind:value={draft.grid_cell_px} />
          </label>
        </div>
      </section>

      <section class="card">
        <h3>Toolbar Items</h3>
        <div class="grid-checks">
          <label class="check"><input type="checkbox" bind:checked={draft.toolbar.show_search} /> Search box</label>
          <label class="check"><input type="checkbox" bind:checked={draft.toolbar.show_view_switcher} /> View switcher</label>
          <label class="check"><input type="checkbox" bind:checked={draft.toolbar.show_favorites_filter} /> Favorites filter</label>
          <label class="check"><input type="checkbox" bind:checked={draft.toolbar.show_duplicates} /> Duplicates button</label>
          <label class="check"><input type="checkbox" bind:checked={draft.toolbar.show_refresh} /> Refresh button</label>
          <label class="check"><input type="checkbox" bind:checked={draft.toolbar.show_upload_status} /> Upload status pill</label>
        </div>
      </section>

      <section class="card">
        <div class="row-between">
          <h3>Library Folders</h3>
          <button class="btn" onclick={addRootFolder}>+ Add Folder</button>
        </div>
        <div class="list">
          {#each draft.root_folders as f}
            <div class="list-row">
              <span>{f}</span>
              <button
                class="btn btn-danger"
                onclick={() => (draft.root_folders = draft.root_folders.filter((x) => x !== f))}
              >Remove</button>
            </div>
          {/each}
        </div>
      </section>

      <section class="card">
        <div class="row-between">
          <h3>Google Photos Auto-Upload (OAuth 2.0)</h3>
          {#if uploadStatus}
            <span class="pill">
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
          Scope: <code>photoslibrary.appendonly</code>. Refresh tokens are stored strictly in KWallet / Secret Service (never plaintext).
          {#if uploadStatus?.last_synced_at}
            Last synced: {formatDate(uploadStatus.last_synced_at)}.
          {/if}
        </p>
        <div class="fields">
          <input type="text" placeholder="OAuth Desktop Client ID" bind:value={draft.google_client_id} />
          <input type="password" placeholder="OAuth Client Secret (optional)" bind:value={draft.google_client_secret} />
        </div>
        <div class="row" style="margin-top: 10px;">
          <button class="btn btn-primary" onclick={onGoogleSignIn}>
            {uploadStatus?.signed_in ? 'Reconnect Google Photos' : 'Sign in with Google'}
          </button>
          {#if uploadStatus?.signed_in}
            <button class="btn" onclick={() => onToggleUploadPaused(!uploadStatus.paused)}>
              {uploadStatus.paused ? 'Resume Auto-Upload' : 'Pause Auto-Upload'}
            </button>
            <button class="btn btn-danger" onclick={onGoogleSignOut}>Sign out</button>
          {/if}
          <button class="btn" onclick={addUploadFolder}>+ Watch Folder</button>
        </div>
        {#if uploadStatus?.last_error}
          <p class="err">{uploadStatus.last_error}</p>
        {/if}
        <div class="list" style="margin-top: 8px;">
          {#each draft.upload_watch_folders as f}
            <div class="list-row">
              <span>{f}</span>
              <button
                class="btn btn-danger"
                onclick={() => (draft.upload_watch_folders = draft.upload_watch_folders.filter((x) => x !== f))}
              >Remove</button>
            </div>
          {/each}
        </div>
      </section>
    </div>

    <footer class="foot">
      <button class="btn" onclick={onClose}>Cancel</button>
      <button
        class="btn btn-primary"
        onclick={() => {
          onSave(draft);
          onClose();
        }}
      >
        Save Settings
      </button>
    </footer>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 95;
    background: rgba(8, 9, 14, 0.78);
    display: grid;
    place-items: center;
    padding: 20px;
  }

  .modal {
    width: min(760px, 100%);
    max-height: 88vh;
    background: var(--surface);
    border: 1px solid var(--outline);
    border-radius: var(--radius-lg);
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .head,
  .foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 14px 20px;
    border-bottom: 1px solid var(--outline);
  }

  .foot {
    border-bottom: 0;
    border-top: 1px solid var(--outline);
    justify-content: flex-end;
    gap: 8px;
  }

  h2 {
    margin: 0;
    font-size: 17px;
  }

  h3 {
    margin: 0 0 10px;
    font-size: 14px;
  }

  .body {
    flex: 1;
    overflow: auto;
    padding: 16px 20px;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .card {
    background: var(--surface-alt);
    border: 1px solid var(--outline);
    border-radius: var(--radius-md);
    padding: 14px;
  }

  .row {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    align-items: center;
  }

  .row-between {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin-bottom: 8px;
  }

  .grid-checks {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(180px, 1fr));
    gap: 8px;
  }

  .check {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 13px;
  }

  .field {
    display: flex;
    align-items: center;
    gap: 10px;
    font-size: 13px;
  }

  .fields {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px;
  }

  .fields input {
    padding: 8px 10px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--outline);
    background: var(--surface);
    font-size: 13px;
  }

  .list {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .list-row {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 8px;
    font-size: 12px;
    padding: 6px 10px;
    background: var(--surface);
    border-radius: var(--radius-sm);
    border: 1px solid var(--outline);
  }

  .hint {
    font-size: 12px;
    color: var(--ink-muted);
    margin: 0 0 10px;
  }

  .pill {
    font-size: 11px;
    font-weight: 700;
    padding: 3px 9px;
    border-radius: 99px;
    background: var(--accent-soft);
    color: var(--accent);
  }

  .err {
    color: var(--danger);
    font-size: 12px;
    margin: 8px 0 0;
  }
</style>
