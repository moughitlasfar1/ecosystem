<script lang="ts">
  import { formatBytes, formatDate, fullImageUrl, thumbUrl, type MediaItem } from '../lib/types';

  let {
    items,
    index,
    onClose,
    onChangeIndex,
    onToggleFavorite,
    onCopy,
    onCast,
    onTrash,
  }: {
    items: MediaItem[];
    index: number;
    onClose: () => void;
    onChangeIndex: (idx: number) => void;
    onToggleFavorite: (path: string) => void;
    onCopy: (path: string) => void;
    onCast: (path: string) => void;
    onTrash: (path: string) => void;
  } = $props();

  let zoom = $state(1);
  let item = $derived(items[index]);
  let filmStart = $derived(Math.max(0, index - 6));
  let filmEnd = $derived(Math.min(items.length, index + 7));

  $effect(() => {
    void index;
    zoom = 1;
  });
</script>

{#if item}
  <div class="overlay" role="dialog" aria-modal="true" aria-label={item.name}>
    <header class="bar">
      <div class="title-wrap">
        <strong>{item.name}</strong>
        <span class="meta">
          {index + 1} / {items.length} ·
          {#if item.width > 0}{item.width}×{item.height} ·{/if}
          {formatBytes(item.size_bytes)} · {formatDate(item.modified_at)}
        </span>
      </div>
      <div class="actions">
        <button class="btn" class:btn-active={item.is_favorite} onclick={() => onToggleFavorite(item.path)}>
          {item.is_favorite ? '★ Favorited' : '☆ Favorite'} (F)
        </button>
        <button class="btn" onclick={() => onCopy(item.path)}>Copy (Ctrl+C)</button>
        <button class="btn btn-primary" onclick={() => onCast(item.path)}>Cast TV (C)</button>
        <button class="btn btn-danger" onclick={() => onTrash(item.path)}>Trash (Del)</button>
        <button class="btn" onclick={() => (zoom = zoom === 1 ? 2 : 1)}>{zoom === 1 ? '2×' : 'Fit'}</button>
        <button class="icon-btn" onclick={onClose} title="Close (Esc)">✕</button>
      </div>
    </header>

    <main class="stage">
      <button
        class="nav prev"
        disabled={index <= 0}
        onclick={() => onChangeIndex(index - 1)}
        title="Previous (←)"
      >‹</button>

      <div class="img-box">
        <img
          src={fullImageUrl(item.path)}
          alt={item.name}
          style={`transform: scale(${zoom});`}
          ondblclick={() => (zoom = zoom === 1 ? 2 : 1)}
        />
      </div>

      <button
        class="nav next"
        disabled={index >= items.length - 1}
        onclick={() => onChangeIndex(index + 1)}
        title="Next (→)"
      >›</button>
    </main>

    <footer class="filmstrip">
      {#each items.slice(filmStart, filmEnd) as f, offset (f.path)}
        {@const realIdx = filmStart + offset}
        <button
          class="film-item"
          class:current={realIdx === index}
          onclick={() => onChangeIndex(realIdx)}
          title={f.name}
        >
          <img src={thumbUrl(f.path, 'normal')} alt="" loading="lazy" decoding="async" />
        </button>
      {/each}
    </footer>
  </div>
{/if}

<style>
  .overlay {
    position: fixed;
    inset: 0;
    z-index: 100;
    background: #0d0e13;
    color: #f0f2f8;
    display: flex;
    flex-direction: column;
  }

  .bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 10px 14px;
    background: #171821;
    border-bottom: 1px solid #2b2e3c;
  }

  .title-wrap {
    min-width: 0;
    display: flex;
    flex-direction: column;
  }

  .title-wrap strong {
    font-size: 14px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .meta {
    font-size: 11px;
    color: #9ba2b8;
  }

  .actions {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: nowrap;
  }

  .stage {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-columns: 56px 1fr 56px;
    align-items: center;
    overflow: hidden;
  }

  .img-box {
    width: 100%;
    height: 100%;
    display: grid;
    place-items: center;
    overflow: auto;
    padding: 12px;
  }

  .img-box img {
    max-width: 100%;
    max-height: 100%;
    object-fit: contain;
    transform-origin: center center;
    transition: transform 140ms ease;
    cursor: zoom-in;
  }

  .nav {
    height: 96px;
    border: 0;
    background: transparent;
    color: #dfe3f2;
    font-size: 38px;
    cursor: pointer;
  }

  .nav:hover:not(:disabled) {
    background: #1f2230;
  }

  .nav:disabled {
    opacity: 0.2;
    cursor: not-allowed;
  }

  .filmstrip {
    display: flex;
    gap: 6px;
    justify-content: center;
    padding: 8px 12px;
    background: #171821;
    border-top: 1px solid #2b2e3c;
    overflow-x: auto;
  }

  .film-item {
    width: 58px;
    height: 44px;
    padding: 0;
    border-radius: 7px;
    border: 2px solid transparent;
    background: #232634;
    overflow: hidden;
    flex: none;
  }

  .film-item.current {
    border-color: var(--accent);
  }

  .film-item img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }
</style>
