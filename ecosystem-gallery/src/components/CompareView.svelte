<script lang="ts">
  import { onMount } from 'svelte';
  import { formatBytes, fullImageUrl, mediaUrl, thumbUrl, type MediaItem } from '../lib/types';

  let {
    items,
    onClose,
    onKeepBest,
    onTrash,
  }: {
    items: MediaItem[];
    onClose: () => void;
    onKeepBest: (path: string) => void;
    onTrash: (path: string) => void;
  } = $props();

  let zoom = $state(1);
  let tx = $state(0);
  let ty = $state(0);
  let dragging = $state(false);
  let startX = 0;
  let startY = 0;
  let focusedPane = $state(0);
  let keptPath = $state<string | null>(null);

  $effect(() => {
    if (items.length === 0) onClose();
    if (focusedPane >= items.length) focusedPane = Math.max(0, items.length - 1);
  });

  function resetTransform() {
    zoom = 1;
    tx = 0;
    ty = 0;
  }

  function onWheel(e: WheelEvent) {
    e.preventDefault();
    const factor = e.deltaY < 0 ? 1.15 : 1 / 1.15;
    const next = Math.max(1, Math.min(6, zoom * factor));
    if (next <= 1.01) {
      resetTransform();
    } else {
      zoom = next;
    }
  }

  function onPointerDown(e: PointerEvent) {
    if (zoom <= 1 || e.button !== 0) return;
    dragging = true;
    startX = e.clientX - tx;
    startY = e.clientY - ty;
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
  }

  function onPointerMove(e: PointerEvent) {
    if (!dragging) return;
    tx = e.clientX - startX;
    ty = e.clientY - startY;
  }

  function onPointerUp() {
    dragging = false;
  }

  function handleKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      onClose();
    } else if (e.key === '0') {
      e.preventDefault();
      resetTransform();
    } else if (['1', '2', '3', '4'].includes(e.key)) {
      const idx = Number(e.key) - 1;
      if (idx < items.length) {
        e.preventDefault();
        focusedPane = idx;
        keptPath = items[idx].path;
        onKeepBest(items[idx].path);
      }
    } else if (e.key === 'Delete' && items[focusedPane]) {
      e.preventDefault();
      onTrash(items[focusedPane].path);
    }
  }

  onMount(() => {
    window.addEventListener('keydown', handleKeydown);
    return () => window.removeEventListener('keydown', handleKeydown);
  });

  let gridClass = $derived(
    items.length >= 4 ? 'cmp-grid four' : items.length === 3 ? 'cmp-grid three' : 'cmp-grid two',
  );
</script>

<div class="cmp-overlay" role="dialog" aria-modal="true" aria-label="Side-by-side compare">
  <header class="cmp-top">
    <div class="cmp-title">
      <button class="circle-btn" onclick={onClose} aria-label="Close">‹</button>
      <strong>Compare ({items.length})</strong>
      <span class="cmp-hint">Scroll to zoom · Drag to pan · Double-click / 0 reset · 1–{items.length} pick best · Del trash</span>
    </div>
    <div class="cmp-actions">
      <span class="zoom-pill">{Math.round(zoom * 100)}%</span>
      <button class="pill-btn" onclick={resetTransform}>Reset Zoom</button>
      <button class="pill-btn primary" onclick={onClose}>Done</button>
    </div>
  </header>

  <div class={gridClass}>
    {#each items as item, idx (item.path)}
      <section
        class={focusedPane === idx ? 'cmp-pane focused' : keptPath === item.path ? 'cmp-pane kept' : 'cmp-pane'}
        aria-label={`Pane ${idx + 1}: ${item.name}`}
      >
        <div
          class={zoom > 1 ? (dragging ? 'pane-stage grabbing' : 'pane-stage zoomable') : 'pane-stage'}
          role="presentation"
          onwheel={onWheel}
          onpointerdown={(e) => {
            focusedPane = idx;
            onPointerDown(e);
          }}
          onpointermove={onPointerMove}
          onpointerup={onPointerUp}
          onpointercancel={onPointerUp}
          ondblclick={resetTransform}
        >
          <span class="pane-num">{idx + 1}</span>
          {#if item.kind === 'video'}
            <video
              class="pane-media"
              src={mediaUrl(item.path)}
              poster={thumbUrl(item.path, 'large')}
              controls
              muted
              playsinline
            >
              <track kind="captions" />
            </video>
          {:else}
            <img
              class="pane-media"
              src={fullImageUrl(item.path)}
              alt={item.name}
              draggable="false"
              style={`transform: translate(${tx}px, ${ty}px) scale(${zoom});`}
            />
          {/if}
        </div>

        <footer class="pane-meta">
          <div class="meta-text">
            <strong title={item.path}>{item.name}</strong>
            <span>
              {formatBytes(item.size_bytes)}
              {#if item.width > 0 && item.height > 0}
                · {item.width}×{item.height}
              {/if}
            </span>
          </div>
          <div class="meta-btns">
            <button
              class={keptPath === item.path ? 'pill-btn keep active' : 'pill-btn keep'}
              onclick={() => {
                focusedPane = idx;
                keptPath = item.path;
                onKeepBest(item.path);
              }}
            >
              {keptPath === item.path ? 'Kept' : 'Keep'}
            </button>
            <button
              class="pill-btn del"
              onclick={() => onTrash(item.path)}
            >
              Trash
            </button>
          </div>
        </footer>
      </section>
    {/each}
  </div>
</div>

<style>
  .cmp-overlay {
    position: fixed;
    inset: 0;
    z-index: 120;
    background: var(--bg);
    color: var(--text);
    display: flex;
    flex-direction: column;
  }

  .cmp-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 10px 16px;
    border-bottom: 1px solid var(--border);
    flex-wrap: wrap;
  }

  .cmp-title,
  .cmp-actions {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .cmp-hint {
    font-size: 12px;
    color: var(--text-muted);
  }

  .zoom-pill {
    font-size: 12px;
    font-weight: 700;
    padding: 4px 10px;
    border-radius: 999px;
    background: var(--surface);
    border: 1px solid var(--border);
    font-variant-numeric: tabular-nums;
  }

  .cmp-grid {
    flex: 1;
    min-height: 0;
    display: grid;
    gap: 8px;
    padding: 10px;
  }

  .cmp-grid.two {
    grid-template-columns: 1fr 1fr;
  }

  .cmp-grid.three {
    grid-template-columns: 1fr 1fr 1fr;
  }

  .cmp-grid.four {
    grid-template-columns: 1fr 1fr;
    grid-template-rows: 1fr 1fr;
  }

  .cmp-pane {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    border-radius: 12px;
    border: 2px solid var(--border);
    background: var(--surface);
    overflow: hidden;
  }

  .cmp-pane.focused {
    border-color: var(--accent);
  }

  .cmp-pane.kept {
    border-color: var(--keep-ink);
  }

  .pane-stage {
    position: relative;
    flex: 1;
    min-height: 0;
    background: #0a0b0e;
    display: flex;
    align-items: center;
    justify-content: center;
    overflow: hidden;
  }

  .pane-stage.zoomable {
    cursor: grab;
  }

  .pane-stage.grabbing {
    cursor: grabbing;
  }

  .pane-num {
    position: absolute;
    top: 8px;
    left: 8px;
    z-index: 3;
    width: 24px;
    height: 24px;
    border-radius: 999px;
    background: rgba(10, 12, 18, 0.82);
    color: #ffffff;
    font-size: 12px;
    font-weight: 800;
    display: grid;
    place-items: center;
  }

  .pane-media {
    display: block;
    max-width: 100%;
    max-height: 100%;
    width: auto;
    height: auto;
    object-fit: contain;
    user-select: none;
    -webkit-user-drag: none;
  }

  .pane-meta {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 8px 12px;
    border-top: 1px solid var(--border);
    background: var(--surface);
  }

  .meta-text {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 1px;
  }

  .meta-text strong {
    font-size: 13px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .meta-text span {
    font-size: 11px;
    color: var(--text-muted);
  }

  .meta-btns {
    display: flex;
    gap: 6px;
    flex: none;
  }

  .pill-btn.keep.active {
    background: var(--keep-bg);
    color: var(--keep-ink);
    border-color: var(--keep-ink);
  }

  .pill-btn.del {
    color: var(--remove-ink);
  }
</style>
