<script lang="ts">
  import { onMount } from 'svelte';
  import { formatBytes, formatDuration, formatShortDate, thumbUrl, type MediaItem } from '../lib/types';

  let {
    items,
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

  const ROW_H = 62;
  const OVERSCAN = 8;

  let scrollEl = $state<HTMLDivElement | null>(null);
  let viewportHeight = $state(640);
  let scrollTop = $state(0);
  let failedThumbs = $state<Set<string>>(new Set());

  let totalHeight = $derived(items.length * ROW_H + 24);
  let startIdx = $derived(Math.max(0, Math.floor(scrollTop / ROW_H) - OVERSCAN));
  let endIdx = $derived(
    Math.min(items.length, Math.ceil((scrollTop + viewportHeight) / ROW_H) + OVERSCAN),
  );
  let visibleItems = $derived(
    items.slice(startIdx, endIdx).map((item, offset) => ({ item, idx: startIdx + offset })),
  );

  function markFailed(path: string) {
    if (failedThumbs.has(path)) return;
    const next = new Set(failedThumbs);
    next.add(path);
    failedThumbs = next;
  }

  function itemThumbSrc(path: string): string {
    const base = thumbUrl(path, 'normal');
    return cacheBust > 0 ? `${base}&v=${cacheBust}` : base;
  }

  $effect(() => {
    void cacheBust;
    failedThumbs = new Set();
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

  $effect(() => {
    if (!onProbeVideo) return;
    for (const { item } of visibleItems) {
      if (item.kind === 'video' && item.duration_secs === null) {
        onProbeVideo(item.path);
      }
    }
  });

  onMount(() => {
    if (!scrollEl) return;
    const ro = new ResizeObserver((entries) => {
      const rect = entries[0]?.contentRect;
      if (!rect) return;
      const h = Math.floor(rect.height);
      if (h > 0 && Math.abs(h - viewportHeight) >= 2) {
        viewportHeight = h;
      }
    });
    ro.observe(scrollEl);
    viewportHeight = Math.floor(scrollEl.clientHeight) || 640;
    return () => ro.disconnect();
  });
</script>

{#if items.length === 0}
  <div class="empty">No media matches the current view.</div>
{:else}
  <div
    class="list-scroll"
    bind:this={scrollEl}
    onscroll={(e) => (scrollTop = (e.currentTarget as HTMLDivElement).scrollTop)}
  >
    <div class="spacer" style={`height:${totalHeight}px;`}>
      <div class="window" style={`transform:translateY(${startIdx * ROW_H}px);`}>
        {#each visibleItems as { item, idx } (item.path)}
          <div
            class={selectedPaths.has(item.path) ? 'row selected' : idx === selectedIndex ? 'row selected' : 'row'}
            style={`height:${ROW_H}px;`}
            role="button"
            tabindex="0"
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
            {#if onToggleSelectPath}
              <button
                class={selectedPaths.has(item.path) ? 'row-check active' : 'row-check'}
                title="Select for Compare (Ctrl+Click)"
                aria-label="Select item"
                onclick={(e) => {
                  e.stopPropagation();
                  onToggleSelectPath(item.path);
                }}
              >{selectedPaths.has(item.path) ? '✓' : ''}</button>
            {/if}
            <div class="thumb-wrap">
              {#if failedThumbs.has(item.path)}
                <div class="thumb fallback">
                  {#if item.kind === 'video'}
                    <svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor"><polygon points="6 4 20 12 6 20 6 4" /></svg>
                  {:else}
                    <span>{item.ext.toUpperCase()}</span>
                  {/if}
                </div>
              {:else}
                <img
                  class="thumb"
                  src={itemThumbSrc(item.path)}
                  alt=""
                  loading="lazy"
                  decoding="async"
                  onload={(e) => {
                    if ((e.currentTarget as HTMLImageElement).naturalWidth === 0) {
                      markFailed(item.path);
                    }
                  }}
                  onerror={() => markFailed(item.path)}
                />
              {/if}
              {#if item.kind === 'video'}
                <span class="play-mini" aria-hidden="true">
                  <svg width="9" height="9" viewBox="0 0 24 24" fill="currentColor"><polygon points="6 4 20 12 6 20 6 4" /></svg>
                </span>
              {/if}
            </div>

            <div class="info">
              <div class="name">
                {item.name}
                {#if item.kind === 'video'}
                  <span class="kind-pill">{item.ext.toUpperCase()}</span>
                {/if}
              </div>
              <div class="sub">
                {formatBytes(item.size_bytes)} · {formatShortDate(item.modified_at)}
                {#if item.kind === 'video' && item.duration_secs != null}
                  · {formatDuration(item.duration_secs)}
                {/if}
                {#if item.width > 0 && item.height > 0}
                  · {item.width}×{item.height}
                {/if}
                {#if item.video_codec}
                  · {item.video_codec.toUpperCase()}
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
    </div>
  </div>
{/if}

<style>
  .list-scroll {
    flex: 1 1 0;
    width: 100%;
    min-height: 0;
    overflow-y: auto;
    overflow-x: hidden;
    overflow-anchor: none;
    scrollbar-gutter: stable;
    position: relative;
    padding: 4px 16px 0;
  }

  .spacer {
    position: relative;
    width: 100%;
  }

  .window {
    display: flex;
    flex-direction: column;
    will-change: transform;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 0 10px;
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

  .row-check {
    width: 20px;
    height: 20px;
    border-radius: 5px;
    border: 1.5px solid var(--border);
    background: var(--bg);
    color: var(--accent-ink);
    font-size: 12px;
    font-weight: 900;
    display: grid;
    place-items: center;
    padding: 0;
    flex: none;
  }

  .row-check.active {
    background: var(--accent);
    border-color: var(--accent);
  }

  .thumb-wrap {
    position: relative;
    width: 44px;
    height: 44px;
    flex: none;
  }

  .thumb {
    width: 44px;
    height: 44px;
    border-radius: 8px;
    object-fit: cover;
    display: block;
    background: var(--surface-alt);
  }

  .fallback {
    display: grid;
    place-items: center;
    color: var(--ink-muted);
    font-size: 9px;
    font-weight: 800;
  }

  .play-mini {
    position: absolute;
    bottom: 3px;
    right: 3px;
    width: 16px;
    height: 16px;
    border-radius: 999px;
    background: rgba(10, 12, 18, 0.8);
    color: #ffffff;
    display: grid;
    place-items: center;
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
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .kind-pill {
    font-size: 10px;
    font-weight: 800;
    padding: 1px 6px;
    border-radius: 999px;
    background: var(--accent-soft);
    color: var(--accent);
    flex: none;
  }

  .sub {
    margin-top: 2px;
    font-size: 12px;
    color: var(--ink-muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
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
    flex: none;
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
