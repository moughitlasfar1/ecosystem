<script lang="ts">
  import { onMount } from 'svelte';
  import { formatDuration, thumbUrl, type MediaItem, type TimeBucket } from '../lib/types';

  let {
    items,
    cellPx = 190,
    tier = 'large',
    timeBucket = 'all',
    selectedIndex = -1,
    selectedPaths = new Set<string>(),
    cacheBust = 0,
    resetKey = '',
    onOpen,
    onSelect,
    onToggleSelectPath,
    onToggleFavorite,
    onProbeVideo,
  }: {
    items: MediaItem[];
    cellPx?: number;
    tier?: 'normal' | 'large';
    timeBucket?: TimeBucket;
    selectedIndex?: number;
    selectedPaths?: Set<string>;
    cacheBust?: number;
    resetKey?: string;
    onOpen: (index: number) => void;
    onSelect: (index: number) => void;
    onToggleSelectPath?: (path: string) => void;
    onToggleFavorite: (path: string) => void;
    onProbeVideo?: (path: string) => void;
  } = $props();

  const GAP = 6;
  const PAD_X = 16;
  const PAD_TOP = 10;
  const PAD_BOTTOM = 24;
  const HEADING_H = 38;
  const OVERSCAN_PX = 420;

  let scrollEl = $state<HTMLDivElement | null>(null);
  let containerWidth = $state(960);
  let viewportHeight = $state(640);
  let scrollTop = $state(0);
  let failedThumbs = $state<Set<string>>(new Set());

  interface Entry {
    item: MediaItem;
    idx: number;
  }

  type VirtualNode =
    | { kind: 'heading'; key: string; label: string; y: number; height: number }
    | { kind: 'row'; key: string; entries: Entry[]; y: number; height: number };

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

  function markThumbFailed(path: string) {
    if (failedThumbs.has(path)) return;
    const next = new Set(failedThumbs);
    next.add(path);
    failedThumbs = next;
  }

  function itemThumbSrc(path: string): string {
    const base = thumbUrl(path, tier);
    return cacheBust > 0 ? `${base}&v=${cacheBust}` : base;
  }

  $effect(() => {
    void cacheBust;
    failedThumbs = new Set();
  });

  let innerWidth = $derived(Math.max(120, Math.floor(containerWidth) - PAD_X * 2));
  let cols = $derived(Math.max(1, Math.floor((innerWidth + GAP) / (Math.max(100, cellPx) + GAP))));
  let tileSize = $derived(Math.max(88, Math.floor((innerWidth - GAP * (cols - 1)) / cols)));

  let layout = $derived.by(() => {
    const groups: { label: string; entries: Entry[] }[] = [];
    if (timeBucket === 'all') {
      groups.push({ label: '', entries: items.map((item, idx) => ({ item, idx })) });
    } else {
      const map = new Map<string, Entry[]>();
      items.forEach((item, idx) => {
        const label = bucketLabel(item.modified_at, timeBucket);
        let list = map.get(label);
        if (!list) {
          list = [];
          map.set(label, list);
        }
        list.push({ item, idx });
      });
      for (const [label, entries] of map.entries()) {
        groups.push({ label, entries });
      }
    }

    const nodes: VirtualNode[] = [];
    let y = PAD_TOP;
    for (const g of groups) {
      if (g.label) {
        nodes.push({
          kind: 'heading',
          key: `h:${g.label}`,
          label: g.label,
          y,
          height: HEADING_H,
        });
        y += HEADING_H;
      }
      for (let i = 0; i < g.entries.length; i += cols) {
        const slice = g.entries.slice(i, i + cols);
        nodes.push({
          kind: 'row',
          key: `r:${g.label}:${slice[0].item.path}`,
          entries: slice,
          y,
          height: tileSize,
        });
        y += tileSize + GAP;
      }
    }
    return { nodes, totalHeight: y + PAD_BOTTOM };
  });

  let visibleNodes = $derived.by(() => {
    const minY = Math.max(0, scrollTop - OVERSCAN_PX);
    const maxY = scrollTop + viewportHeight + OVERSCAN_PX;
    return layout.nodes.filter((n) => n.y + n.height >= minY && n.y <= maxY);
  });

  // Reset scroll ONLY when search query, active section/folder, or filter pill actually changes.
  // Never clamp/reset during normal scrolling or container resizes.
  let prevResetKey = '';
  $effect(() => {
    const key = resetKey;
    if (key !== prevResetKey) {
      prevResetKey = key;
      if (scrollEl) scrollEl.scrollTop = 0;
      scrollTop = 0;
    }
  });

  // Lazily request ffprobe metadata for visible videos missing duration
  $effect(() => {
    if (!onProbeVideo) return;
    for (const node of visibleNodes) {
      if (node.kind !== 'row') continue;
      for (const { item } of node.entries) {
        if (item.kind === 'video' && item.duration_secs === null) {
          onProbeVideo(item.path);
        }
      }
    }
  });

  onMount(() => {
    if (!scrollEl) return;
    const ro = new ResizeObserver((entries) => {
      const rect = entries[0]?.contentRect;
      if (!rect) return;
      const w = Math.floor(rect.width);
      const h = Math.floor(rect.height);
      if (w > 0 && Math.abs(w - containerWidth) >= 2) {
        containerWidth = w;
      }
      if (h > 0 && Math.abs(h - viewportHeight) >= 2) {
        viewportHeight = h;
      }
    });
    ro.observe(scrollEl);
    containerWidth = Math.floor(scrollEl.clientWidth) || 960;
    viewportHeight = Math.floor(scrollEl.clientHeight) || 640;
    return () => ro.disconnect();
  });
</script>

{#if items.length === 0}
  <div class="empty">
    <svg width="36" height="36" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6">
      <rect x="3" y="4" width="18" height="16" rx="3" />
      <circle cx="9" cy="10" r="1.5" />
      <path d="M21 16l-5-5-4 4-3-3-6 6" />
    </svg>
    <h3>No media here</h3>
    <p>Add a folder from Settings or switch your filter.</p>
  </div>
{:else}
  <div
    class="wall-scroll"
    bind:this={scrollEl}
    onscroll={(e) => (scrollTop = (e.currentTarget as HTMLDivElement).scrollTop)}
  >
    <div class="spacer" style={`height:${layout.totalHeight}px;`}>
      {#each visibleNodes as node (node.key)}
        {#if node.kind === 'heading'}
          <h3
            class="group-heading"
            style={`transform:translateY(${node.y}px); left:${PAD_X}px; right:${PAD_X}px;`}
          >
            {node.label}
          </h3>
        {:else}
          <div
            class="row"
            style={`transform:translateY(${node.y}px); left:${PAD_X}px; right:${PAD_X}px; height:${node.height}px; grid-template-columns:repeat(${cols}, 1fr); gap:${GAP}px;`}
          >
            {#each node.entries as { item, idx } (item.path)}
              <div
                class={selectedPaths.has(item.path) ? 'tile multi-selected' : idx === selectedIndex ? 'tile selected' : 'tile'}
                role="button"
                tabindex="0"
                title={item.name}
                onclick={(e) => {
                  if ((e.ctrlKey || e.metaKey) && onToggleSelectPath) {
                    e.preventDefault();
                    onToggleSelectPath(item.path);
                  } else {
                    onSelect(idx);
                  }
                }}
                ondblclick={() => onOpen(idx)}
                onkeydown={(e) => {
                  if (e.key === 'Enter' || e.key === ' ') {
                    e.preventDefault();
                    onOpen(idx);
                  }
                }}
              >
                {#if failedThumbs.has(item.path)}
                  <div class="fallback-thumb">
                    {#if item.kind === 'video'}
                      <svg width="28" height="28" viewBox="0 0 24 24" fill="currentColor"><polygon points="8 5 19 12 8 19 8 5" /></svg>
                    {:else}
                      <svg width="26" height="26" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><rect x="3" y="4" width="18" height="16" rx="2.5" /><path d="M21 16l-5-5-4 4-3-3-6 6" /></svg>
                    {/if}
                    <span>{item.ext.toUpperCase()}</span>
                  </div>
                {:else}
                  <img
                    src={itemThumbSrc(item.path)}
                    alt={item.name}
                    loading="lazy"
                    decoding="async"
                    onload={(e) => {
                      if ((e.currentTarget as HTMLImageElement).naturalWidth === 0) {
                        markThumbFailed(item.path);
                      }
                    }}
                    onerror={() => markThumbFailed(item.path)}
                  />
                {/if}

                {#if onToggleSelectPath}
                  <button
                    class={selectedPaths.has(item.path) ? 'sel-check active' : 'sel-check'}
                    title="Select for Compare (Ctrl+Click)"
                    aria-label="Select item"
                    onclick={(e) => {
                      e.stopPropagation();
                      onToggleSelectPath(item.path);
                    }}
                  >
                    {#if selectedPaths.has(item.path)}✓{/if}
                  </button>
                {/if}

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

                {#if item.kind === 'video'}
                  <span class="video-badge">
                    <svg width="10" height="10" viewBox="0 0 24 24" fill="currentColor"><polygon points="6 4 20 12 6 20 6 4" /></svg>
                    <span>{formatDuration(item.duration_secs) || item.ext.toUpperCase()}</span>
                  </span>
                {/if}

                {#if item.is_phone_recent}
                  <span class="phone-dot" title="From Phone"></span>
                {/if}
              </div>
            {/each}
          </div>
        {/if}
      {/each}
    </div>
  </div>
{/if}

<style>
  .wall-scroll {
    flex: 1 1 0;
    width: 100%;
    min-height: 0;
    overflow-y: auto;
    overflow-x: hidden;
    overflow-anchor: none;
    scrollbar-gutter: stable;
    position: relative;
  }

  .spacer {
    position: relative;
    width: 100%;
  }

  .group-heading {
    position: absolute;
    top: 0;
    margin: 0;
    padding-top: 12px;
    font-size: 15px;
    font-weight: 800;
    color: var(--ink);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .row {
    position: absolute;
    top: 0;
    display: grid;
    will-change: transform;
  }

  .tile {
    position: relative;
    width: 100%;
    height: 100%;
    border-radius: 10px;
    overflow: hidden;
    background: var(--surface-alt);
    cursor: pointer;
    outline: none;
  }

  .tile.selected {
    box-shadow: 0 0 0 3px var(--accent);
  }

  .tile.multi-selected {
    box-shadow: 0 0 0 3px var(--accent);
  }

  .sel-check {
    position: absolute;
    top: 7px;
    left: 7px;
    width: 22px;
    height: 22px;
    border-radius: 6px;
    border: 2px solid rgba(255, 255, 255, 0.9);
    background: rgba(12, 14, 20, 0.56);
    color: #ffffff;
    font-size: 13px;
    font-weight: 900;
    display: grid;
    place-items: center;
    padding: 0;
    opacity: 0;
  }

  .tile:hover .sel-check,
  .sel-check.active {
    opacity: 1;
  }

  .sel-check.active {
    background: var(--accent);
    border-color: var(--accent);
  }

  img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }

  .fallback-thumb {
    width: 100%;
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 5px;
    color: var(--ink-muted);
    background: var(--surface-alt);
    font-size: 11px;
    font-weight: 800;
    letter-spacing: 0.04em;
  }

  .heart {
    position: absolute;
    top: 7px;
    right: 7px;
    width: 28px;
    height: 28px;
    border-radius: 999px;
    border: 0;
    background: rgba(15, 17, 23, 0.62);
    color: #ffffff;
    display: grid;
    place-items: center;
    opacity: 0;
  }

  .tile:hover .heart,
  .heart.active {
    opacity: 1;
  }

  .heart.active {
    color: #ff5c72;
    background: rgba(255, 255, 255, 0.94);
  }

  .video-badge {
    position: absolute;
    bottom: 7px;
    right: 7px;
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 3px 7px;
    border-radius: 999px;
    background: rgba(10, 12, 18, 0.78);
    color: #ffffff;
    font-size: 11px;
    font-weight: 700;
    line-height: 1;
    pointer-events: none;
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
