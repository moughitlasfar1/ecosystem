<script lang="ts">
  import { thumbUrl, type MediaItem, type TimeBucket } from '../lib/types';

  let {
    items,
    cellPx = 190,
    tier = 'large',
    timeBucket = 'all',
    selectedIndex = -1,
    onOpen,
    onSelect,
    onToggleFavorite,
  }: {
    items: MediaItem[];
    cellPx?: number;
    tier?: 'normal' | 'large';
    timeBucket?: TimeBucket;
    selectedIndex?: number;
    onOpen: (index: number) => void;
    onSelect: (index: number) => void;
    onToggleFavorite: (path: string) => void;
  } = $props();

  interface PhotoGroup {
    label: string;
    entries: { item: MediaItem; idx: number }[];
  }

  function bucketLabel(epochSecs: number, bucket: TimeBucket): string {
    if (!epochSecs) return 'Unknown Date';
    const d = new Date(epochSecs * 1000);
    if (bucket === 'years') return String(d.getFullYear());
    if (bucket === 'months') {
      return d.toLocaleDateString(undefined, { month: 'long', year: 'numeric' });
    }
    return d.toLocaleDateString(undefined, {
      weekday: 'short',
      day: 'numeric',
      month: 'long',
      year: 'numeric',
    });
  }

  let groups = $derived.by((): PhotoGroup[] => {
    if (timeBucket === 'all') {
      return [{ label: '', entries: items.map((item, idx) => ({ item, idx })) }];
    }
    const map = new Map<string, { item: MediaItem; idx: number }[]>();
    items.forEach((item, idx) => {
      const label = bucketLabel(item.modified_at, timeBucket);
      let list = map.get(label);
      if (!list) {
        list = [];
        map.set(label, list);
      }
      list.push({ item, idx });
    });
    return Array.from(map.entries()).map(([label, entries]) => ({ label, entries }));
  });
</script>

{#if items.length === 0}
  <div class="empty">
    <svg width="36" height="36" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6">
      <rect x="3" y="4" width="18" height="16" rx="3" />
      <circle cx="9" cy="10" r="1.5" />
      <path d="M21 16l-5-5-4 4-3-3-6 6" />
    </svg>
    <h3>No photos here</h3>
    <p>Add a folder from the sidebar or switch your filter.</p>
  </div>
{:else}
  <div class="wall">
    {#each groups as group (group.label || '__all__')}
      {#if group.label}
        <h3 class="group-heading">{group.label}</h3>
      {/if}
      <div
        class="grid"
        style={`grid-template-columns: repeat(auto-fill, minmax(${cellPx}px, 1fr));`}
      >
        {#each group.entries as { item, idx } (item.path)}
          <div
            class={idx === selectedIndex ? 'tile selected' : 'tile'}
            role="button"
            tabindex="0"
            title={item.name}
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
              src={thumbUrl(item.path, tier)}
              alt={item.name}
              loading="lazy"
              decoding="async"
            />
            <button
              class={item.is_favorite ? 'heart active' : 'heart'}
              title="Favorite (F)"
              aria-label="Favorite"
              onclick={(e) => {
                e.stopPropagation();
                onToggleFavorite(item.path);
              }}
            >
              <svg width="15" height="15" viewBox="0 0 24 24" fill={item.is_favorite ? 'currentColor' : 'none'} stroke="currentColor" stroke-width="2">
                <path d="M20.84 4.61a5.5 5.5 0 0 0-7.78 0L12 5.67l-1.06-1.06a5.5 5.5 0 0 0-7.78 7.78L12 21.23l8.84-8.84a5.5 5.5 0 0 0 0-7.78z" />
              </svg>
            </button>
            {#if item.is_phone_recent}
              <span class="phone-dot" title="From Phone"></span>
            {/if}
          </div>
        {/each}
      </div>
    {/each}
  </div>
{/if}

<style>
  .wall {
    padding: 8px 16px 24px;
  }

  .group-heading {
    margin: 16px 0 8px;
    font-size: 16px;
    font-weight: 800;
    color: var(--ink);
  }

  .grid {
    display: grid;
    gap: 6px;
    align-content: start;
  }

  .tile {
    position: relative;
    aspect-ratio: 1 / 1;
    border-radius: 10px;
    overflow: hidden;
    background: var(--surface-alt);
    cursor: pointer;
    outline: none;
  }

  .tile.selected {
    box-shadow: 0 0 0 3px var(--accent);
  }

  img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }

  .heart {
    position: absolute;
    top: 7px;
    right: 7px;
    width: 28px;
    height: 28px;
    border-radius: 999px;
    border: 0;
    background: rgba(15, 17, 23, 0.55);
    color: #ffffff;
    display: grid;
    place-items: center;
    opacity: 0;
    transition: opacity 120ms ease;
  }

  .tile:hover .heart,
  .heart.active {
    opacity: 1;
  }

  .heart.active {
    color: #ff5c72;
    background: rgba(255, 255, 255, 0.92);
  }

  .phone-dot {
    position: absolute;
    bottom: 7px;
    left: 7px;
    width: 9px;
    height: 9px;
    border-radius: 999px;
    background: var(--accent);
    box-shadow: 0 0 0 2px rgba(255, 255, 255, 0.9);
  }

  .empty {
    padding: 96px 24px;
    text-align: center;
    color: var(--ink-muted);
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
  }

  .empty h3 {
    color: var(--ink);
    margin: 4px 0 0;
    font-size: 16px;
  }

  .empty p {
    margin: 0;
    font-size: 13px;
  }
</style>
