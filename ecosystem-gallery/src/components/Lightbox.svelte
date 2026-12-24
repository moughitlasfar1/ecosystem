<script lang="ts">
  import { formatBytes, formatLightboxDate, fullImageUrl, thumbUrl, type MediaItem } from '../lib/types';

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
  let rotation = $state(0);
  let showInfo = $state(false);
  let playing = $state(false);

  let item = $derived(items[index]);
  let stamp = $derived(item ? formatLightboxDate(item.modified_at) : { date: '', time: '' });
  let filmStart = $derived(Math.max(0, index - 8));
  let filmEnd = $derived(Math.min(items.length, index + 9));
  let filmItems = $derived(
    items.slice(filmStart, filmEnd).map((f, offset) => ({ item: f, realIdx: filmStart + offset })),
  );

  $effect(() => {
    void index;
    zoom = 1;
    rotation = 0;
  });

  $effect(() => {
    if (!playing) return;
    const t = setInterval(() => {
      if (index < items.length - 1) onChangeIndex(index + 1);
      else playing = false;
    }, 3000);
    return () => clearInterval(t);
  });
</script>

{#if item}
  <div class="overlay" role="dialog" aria-modal="true" aria-label={item.name}>
    <header class="topbar">
      <button class="circle-btn" onclick={onClose} title="Back (Esc)" aria-label="Close">
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round">
          <polyline points="15 18 9 12 15 6" />
        </svg>
      </button>

      <div class="center-stamp">
        <div class="date">{stamp.date}</div>
        <div class="time">{stamp.time}</div>
      </div>

      <div class="action-pill">
        <button class={playing ? 'tb-btn active' : 'tb-btn'} onclick={() => (playing = !playing)} title="Slideshow">
          {#if playing}
            <svg width="15" height="15" viewBox="0 0 24 24" fill="currentColor"><rect x="6" y="4" width="4" height="16" rx="1" /><rect x="14" y="4" width="4" height="16" rx="1" /></svg>
          {:else}
            <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round"><polygon points="6 4 20 12 6 20 6 4" /></svg>
          {/if}
        </button>
        <button class="tb-btn" onclick={() => (rotation -= 90)} title="Rotate left">
          <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M3 12a9 9 0 1 0 3-6.7L3 8" /><path d="M3 3v5h5" /></svg>
        </button>
        <button class="tb-btn" onclick={() => (rotation += 90)} title="Rotate right">
          <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M21 12a9 9 0 1 1-3-6.7L21 8" /><path d="M21 3v5h-5" /></svg>
        </button>
        <button class={item.is_favorite ? 'tb-btn fav' : 'tb-btn'} onclick={() => onToggleFavorite(item.path)} title="Favorite (F)">
          <svg width="15" height="15" viewBox="0 0 24 24" fill={item.is_favorite ? 'currentColor' : 'none'} stroke="currentColor" stroke-width="2">
            <path d="M20.84 4.61a5.5 5.5 0 0 0-7.78 0L12 5.67l-1.06-1.06a5.5 5.5 0 0 0-7.78 7.78L12 21.23l8.84-8.84a5.5 5.5 0 0 0 0-7.78z" />
          </svg>
        </button>
        <button class={showInfo ? 'tb-btn active' : 'tb-btn'} onclick={() => (showInfo = !showInfo)} title="Info">
          <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="12" cy="12" r="9" /><line x1="12" y1="10" x2="12" y2="16" /><circle cx="12" cy="7" r="0.6" fill="currentColor" /></svg>
        </button>
        <button class="tb-btn" onclick={() => onCopy(item.path)} title="Copy to Ecosystem clipboard (Ctrl+C)">
          <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect x="9" y="9" width="11" height="11" rx="2" /><path d="M5 15V5a2 2 0 0 1 2-2h10" /></svg>
        </button>
        <button class="tb-btn" onclick={() => onCast(item.path)} title="Cast to Android TV (C)">
          <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M2 8V6a2 2 0 0 1 2-2h16a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2h-6" /><path d="M2 20h.01M2 16a4 4 0 0 1 4 4M2 12a8 8 0 0 1 8 8" /></svg>
        </button>
        <button class="tb-btn danger" onclick={() => onTrash(item.path)} title="Move to Trash (Del)">
          <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><polyline points="3 6 5 6 21 6" /><path d="M19 6l-1 14H6L5 6m5 0V4h4v2" /></svg>
        </button>
      </div>
    </header>

    <main class="stage">
      <div class="img-box">
        <img
          src={fullImageUrl(item.path)}
          alt={item.name}
          style={`transform: scale(${zoom}) rotate(${rotation}deg);`}
          ondblclick={() => (zoom = zoom === 1 ? 2 : 1)}
        />
      </div>

      {#if showInfo}
        <aside class="info-card">
          <h4>{item.name}</h4>
          <div class="kv"><span>Size</span><strong>{formatBytes(item.size_bytes)}</strong></div>
          <div class="kv"><span>Resolution</span><strong>{item.width > 0 ? `${item.width} × ${item.height}` : item.ext.toUpperCase()}</strong></div>
          <div class="kv"><span>Folder</span><strong class="path">{item.folder}</strong></div>
        </aside>
      {/if}
    </main>

    <footer class="filmstrip">
      {#each filmItems as entry (entry.item.path)}
        <button
          class={entry.realIdx === index ? 'film current' : 'film'}
          onclick={() => onChangeIndex(entry.realIdx)}
          title={entry.item.name}
        >
          <img src={thumbUrl(entry.item.path, 'normal')} alt="" loading="lazy" decoding="async" />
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
    background: var(--main-bg);
    color: var(--ink);
    display: flex;
    flex-direction: column;
  }

  .topbar {
    display: grid;
    grid-template-columns: 1fr auto 1fr;
    align-items: center;
    padding: 10px 16px;
    gap: 12px;
  }

  .center-stamp {
    text-align: center;
  }

  .date {
    font-size: 13px;
    font-weight: 800;
  }

  .time {
    font-size: 11px;
    color: var(--ink-muted);
  }

  .action-pill {
    justify-self: end;
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 4px 6px;
    border-radius: 999px;
    border: 1px solid var(--hairline);
    background: var(--surface);
  }

  .tb-btn {
    width: 30px;
    height: 30px;
    border: 0;
    border-radius: 999px;
    background: transparent;
    color: var(--ink);
    display: grid;
    place-items: center;
  }

  .tb-btn:hover {
    background: var(--surface-alt);
  }

  .tb-btn.active {
    background: var(--accent-soft);
    color: var(--accent);
  }

  .tb-btn.fav {
    color: #e11d48;
  }

  .tb-btn.danger:hover {
    color: var(--remove-ink);
  }

  .stage {
    position: relative;
    flex: 1;
    min-height: 0;
    display: flex;
    overflow: hidden;
    padding: 8px 24px;
  }

  .img-box {
    flex: 1;
    display: grid;
    place-items: center;
    overflow: auto;
  }

  .img-box img {
    max-width: 100%;
    max-height: 100%;
    object-fit: contain;
    transition: transform 140ms ease;
    cursor: zoom-in;
    border-radius: 4px;
  }

  .info-card {
    position: absolute;
    top: 12px;
    right: 20px;
    width: 260px;
    padding: 14px;
    border-radius: 14px;
    background: var(--surface);
    border: 1px solid var(--hairline);
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.14);
  }

  .info-card h4 {
    margin: 0 0 10px;
    font-size: 13px;
    word-break: break-word;
  }

  .kv {
    display: flex;
    justify-content: space-between;
    gap: 10px;
    font-size: 12px;
    padding: 4px 0;
    border-bottom: 1px solid var(--hairline);
  }

  .kv span {
    color: var(--ink-muted);
  }

  .kv .path {
    text-align: right;
    word-break: break-all;
    max-width: 150px;
  }

  .filmstrip {
    display: flex;
    gap: 6px;
    justify-content: center;
    padding: 8px 16px 12px;
    overflow-x: auto;
  }

  .film {
    width: 44px;
    height: 44px;
    padding: 0;
    border-radius: 6px;
    border: 2px solid transparent;
    background: var(--surface-alt);
    overflow: hidden;
    flex: none;
  }

  .film.current {
    border-color: var(--accent);
    transform: scale(1.06);
  }

  .film img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }
</style>
