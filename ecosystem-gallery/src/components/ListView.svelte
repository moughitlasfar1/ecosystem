<script lang="ts">
  import { formatBytes, formatShortDate, thumbUrl, type MediaItem } from '../lib/types';

  let {
    items,
    selectedIndex = -1,
    onOpen,
    onSelect,
    onToggleFavorite,
  }: {
    items: MediaItem[];
    selectedIndex?: number;
    onOpen: (index: number) => void;
    onSelect: (index: number) => void;
    onToggleFavorite: (path: string) => void;
  } = $props();
</script>

{#if items.length === 0}
  <div class="empty">No photos match the current view.</div>
{:else}
  <div class="list">
    {#each items as item, idx (item.path)}
      <div
        class={idx === selectedIndex ? 'row selected' : 'row'}
        role="button"
        tabindex="0"
        onclick={() => onSelect(idx)}
        ondblclick={() => onOpen(idx)}
        onkeydown={(e) => {
          if (e.key === 'Enter' || e.key === ' ') {
            e.preventDefault();
            onOpen(idx);
          }
        }}
      >
        <img
          class="thumb"
          src={thumbUrl(item.path, 'normal')}
          alt=""
          loading="lazy"
          decoding="async"
        />
        <div class="info">
          <div class="name">{item.name}</div>
          <div class="sub">
            {formatBytes(item.size_bytes)} · {formatShortDate(item.modified_at)}
            {#if item.width > 0 && item.height > 0}
              · {item.width}×{item.height}
            {/if}
          </div>
        </div>
        <button
          class={item.is_favorite ? 'heart active' : 'heart'}
          title="Favorite (F)"
          aria-label="Favorite"
          onclick={(e) => {
            e.stopPropagation();
            onToggleFavorite(item.path);
          }}
        >
          <svg width="17" height="17" viewBox="0 0 24 24" fill={item.is_favorite ? 'currentColor' : 'none'} stroke="currentColor" stroke-width="1.8">
            <path d="M20.84 4.61a5.5 5.5 0 0 0-7.78 0L12 5.67l-1.06-1.06a5.5 5.5 0 0 0-7.78 7.78L12 21.23l8.84-8.84a5.5 5.5 0 0 0 0-7.78z" />
          </svg>
        </button>
      </div>
    {/each}
  </div>
{/if}

<style>
  .list {
    padding: 4px 16px 24px;
    display: flex;
    flex-direction: column;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 9px 10px;
    border-bottom: 1px solid var(--hairline);
    border-radius: 10px;
    cursor: pointer;
    outline: none;
  }

  .row:hover {
    background: var(--surface);
  }

  .row.selected {
    background: var(--accent-soft);
  }

  .thumb {
    width: 44px;
    height: 44px;
    border-radius: 8px;
    object-fit: cover;
    flex: none;
    background: var(--surface-alt);
  }

  .info {
    min-width: 0;
    flex: 1;
  }

  .name {
    font-size: 14px;
    font-weight: 700;
    color: var(--ink);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .sub {
    margin-top: 2px;
    font-size: 12px;
    color: var(--ink-muted);
  }

  .heart {
    width: 34px;
    height: 34px;
    border: 0;
    background: transparent;
    color: var(--ink-muted);
    display: grid;
    place-items: center;
    border-radius: 999px;
  }

  .heart:hover {
    background: var(--surface-alt);
    color: var(--ink);
  }

  .heart.active {
    color: var(--accent);
  }

  .empty {
    padding: 80px 24px;
    text-align: center;
    color: var(--ink-muted);
    font-size: 13px;
  }
</style>
