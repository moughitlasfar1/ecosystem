<script lang="ts">
  import { formatBytes, thumbUrl, type MediaItem } from '../lib/types';

  let {
    items,
    cellPx = 196,
    tier = 'large',
    selectedIndex = -1,
    onOpen,
    onSelect,
    onToggleFavorite,
  }: {
    items: MediaItem[];
    cellPx?: number;
    tier?: 'normal' | 'large';
    selectedIndex?: number;
    onOpen: (index: number) => void;
    onSelect: (index: number) => void;
    onToggleFavorite: (path: string) => void;
  } = $props();
</script>

{#if items.length === 0}
  <div class="empty">
    <h3>No images found</h3>
    <p>Add a folder in Settings or refresh the library.</p>
  </div>
{:else}
  <div class="grid" style={`grid-template-columns: repeat(auto-fill, minmax(${cellPx}px, 1fr));`}>
    {#each items as item, idx (item.path)}
      <div
        class="card"
        class:selected={idx === selectedIndex}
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
        <div class="thumb-wrap">
          <img
            src={thumbUrl(item.path, tier)}
            alt={item.name}
            loading="lazy"
            decoding="async"
          />
          <button
            class="fav-btn"
            class:active={item.is_favorite}
            title="Toggle favorite (F)"
            onclick={(e) => {
              e.stopPropagation();
              onToggleFavorite(item.path);
            }}
          >
            {item.is_favorite ? '★' : '☆'}
          </button>
          {#if item.is_phone_recent}
            <span class="phone-badge">Phone</span>
          {/if}
        </div>
        <div class="meta">
          <div class="name" title={item.name}>{item.name}</div>
          <div class="sub">
            {#if item.width > 0 && item.height > 0}
              {item.width}×{item.height} ·
            {/if}
            {formatBytes(item.size_bytes)}
          </div>
        </div>
      </div>
    {/each}
  </div>
{/if}

<style>
  .grid {
    display: grid;
    gap: 12px;
    padding: 16px;
    align-content: start;
  }

  .card {
    background: var(--surface);
    border: 1px solid var(--outline);
    border-radius: var(--radius-md);
    overflow: hidden;
    display: flex;
    flex-direction: column;
    cursor: pointer;
    outline: none;
  }

  .card:hover {
    border-color: var(--accent);
  }

  .card.selected {
    border-color: var(--accent);
    box-shadow: 0 0 0 2px color-mix(in srgb, var(--accent) 40%, transparent);
  }

  .thumb-wrap {
    position: relative;
    aspect-ratio: 4 / 3;
    background: var(--surface-alt);
    overflow: hidden;
  }

  img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }

  .fav-btn {
    position: absolute;
    top: 8px;
    right: 8px;
    width: 28px;
    height: 28px;
    border-radius: 50%;
    border: 1px solid var(--outline);
    background: var(--surface);
    color: var(--ink-muted);
    font-size: 14px;
    display: grid;
    place-items: center;
    opacity: 0.85;
  }

  .fav-btn.active {
    color: #f5bf5b;
    border-color: #f5bf5b;
    opacity: 1;
  }

  .phone-badge {
    position: absolute;
    bottom: 8px;
    left: 8px;
    padding: 2px 7px;
    border-radius: 8px;
    font-size: 11px;
    font-weight: 700;
    background: var(--accent);
    color: var(--accent-ink);
  }

  .meta {
    padding: 8px 10px 10px;
  }

  .name {
    font-size: 13px;
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .sub {
    margin-top: 2px;
    font-size: 11px;
    color: var(--ink-muted);
  }

  .empty {
    padding: 72px 24px;
    text-align: center;
    color: var(--ink-muted);
  }

  .empty h3 {
    color: var(--ink);
    margin: 0 0 6px;
  }
</style>
