<script lang="ts">
  import { formatClipText } from '../lib/format';
  import type { ClipboardHistorySummary } from '../lib/types';
  import type { TargetDevice } from './DeviceStrip.svelte';

  let {
    items,
    activeTarget,
    targetLabel,
    dragHovering = false,
    onCopyItem,
    onSendItem,
    onPickAndSendFile,
  }: {
    items: ClipboardHistorySummary[];
    activeTarget: TargetDevice;
    targetLabel: string;
    dragHovering?: boolean;
    onCopyItem: (id: string) => void;
    onSendItem: (id: string) => void;
    onPickAndSendFile: () => void;
  } = $props();

  const recentItems = $derived(items.slice(0, 3));
  const sendLabel = $derived(activeTarget === 'pc' ? 'Sync' : `Send to ${targetLabel}`);
  const dropTargetLabel = $derived(activeTarget === 'tv' ? 'Smart TV' : 'Pixel 9');
</script>

<section class="clip-zone" class:drag-active={dragHovering} aria-label="Recent clipboard and quick drop">
  <div class="zone-header">
    <span class="zone-title">Recent Clipboard</span>
    <span class="zone-hint">Encrypted</span>
  </div>

  {#if recentItems.length === 0}
    <div class="empty-clip">Copy text or a link on any device to see it here.</div>
  {:else}
    <ul class="clip-list">
      {#each recentItems as item (item.id)}
        <li class="clip-row">
          <div class="clip-content">
            <span class="clip-text" dir="auto">
              {formatClipText(item.preview, item.is_url, 32)}
            </span>
            <span class="clip-meta">{item.source === 'local' ? 'This PC' : item.source}</span>
          </div>
          <div class="clip-actions">
            <button
              type="button"
              class="mini-btn"
              onclick={() => onCopyItem(item.id)}
              title="Copy to this PC"
            >
              Copy
            </button>
            <button
              type="button"
              class="mini-btn primary"
              onclick={() => onSendItem(item.id)}
              title={sendLabel}
            >
              {activeTarget === 'pc' ? 'Sync' : 'Send'}
            </button>
          </div>
        </li>
      {/each}
    </ul>
  {/if}

  <button type="button" class="drop-btn" onclick={onPickAndSendFile}>
    <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M12 16V4m0 0l-4 4m4-4l4 4" />
      <path d="M4 17v2a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-2" />
    </svg>
    <span>{dragHovering ? `Drop to send to ${dropTargetLabel}` : `Send File to ${dropTargetLabel}`}</span>
  </button>
</section>

<style>
  .clip-zone {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px 14px;
    border-radius: 20px;
    background: var(--m3-surface);
    border: 1px solid var(--m3-card-border);
    flex: 1;
    min-height: 0;
    transition: transform var(--motion-fast) var(--ease-out), opacity var(--motion-fast) var(--ease-out);
  }

  .clip-zone.drag-active {
    transform: scale(0.985);
    outline: 2px dashed var(--m3-primary);
    outline-offset: -3px;
  }

  .zone-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-shrink: 0;
  }

  .zone-title {
    font-size: 11px;
    font-weight: 800;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--m3-ink-muted);
  }

  .zone-hint {
    font-size: 10px;
    font-weight: 700;
    color: var(--m3-teal);
  }

  .empty-clip {
    flex: 1;
    display: grid;
    place-items: center;
    text-align: center;
    font-size: 12px;
    color: var(--m3-ink-muted);
    padding: 10px;
  }

  .clip-list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
    flex: 1;
    min-height: 0;
    overflow-y: auto;
  }

  .clip-row {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 10px;
    border-radius: 12px;
    background: var(--md-sys-color-surface-container-low);
    min-width: 0;
  }

  .clip-content {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
    flex: 1;
  }

  .clip-text {
    font-size: 12px;
    font-weight: 600;
    color: var(--m3-ink);
    white-space: nowrap;
    overflow: hidden;
  }

  .clip-meta {
    font-size: 10px;
    font-weight: 600;
    color: var(--m3-ink-muted);
    text-transform: capitalize;
  }

  .clip-actions {
    display: flex;
    align-items: center;
    gap: 4px;
    flex-shrink: 0;
  }

  .mini-btn {
    height: 26px;
    padding: 0 9px;
    border: none;
    border-radius: 8px;
    background: var(--md-sys-color-surface-container-high);
    color: var(--m3-ink);
    font-size: 11px;
    font-weight: 700;
    cursor: pointer;
    white-space: nowrap;
  }

  .mini-btn:hover {
    opacity: 0.88;
  }

  .mini-btn.primary {
    background: var(--m3-primary-container);
    color: var(--m3-on-primary-container);
  }

  .drop-btn {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 7px;
    height: 36px;
    border: 1px dashed var(--md-sys-color-outline-variant);
    border-radius: 12px;
    background: var(--md-sys-color-surface-container-low);
    color: var(--m3-primary);
    font-size: 12px;
    font-weight: 700;
    cursor: pointer;
    flex-shrink: 0;
  }

  .drop-btn:hover {
    background: var(--m3-primary-container);
    color: var(--m3-on-primary-container);
    border-style: solid;
  }
</style>
