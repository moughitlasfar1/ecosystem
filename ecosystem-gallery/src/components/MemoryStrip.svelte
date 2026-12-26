<script lang="ts">
  import { thumbUrl, type MemoryHighlight } from '../lib/types';

  let {
    highlights,
    onOpenHighlight,
    onDismiss,
  }: {
    highlights: MemoryHighlight[];
    onOpenHighlight: (h: MemoryHighlight) => void;
    onDismiss: () => void;
  } = $props();
</script>

{#if highlights.length > 0}
  <section class="mem-strip" aria-label="Memories">
    <div class="mem-cards">
      {#each highlights as h (h.id)}
        <button class="mem-card" onclick={() => onOpenHighlight(h)} title={`Open ${h.title}`}>
          <div class="mem-thumb">
            {#if h.cover_path}
              <img src={thumbUrl(h.cover_path, 'normal')} alt="" loading="lazy" decoding="async" />
            {/if}
          </div>
          <div class="mem-info">
            <span class="mem-title">{h.title}</span>
            <span class="mem-sub">{h.count} item{h.count === 1 ? '' : 's'} · {h.subtitle}</span>
          </div>
        </button>
      {/each}
    </div>
    <button class="mem-dismiss" onclick={onDismiss} title="Hide Memories strip" aria-label="Dismiss memories">×</button>
  </section>
{/if}

<style>
  .mem-strip {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 16px;
    border-bottom: 1px solid var(--border);
    background: var(--surface);
    flex: 0 0 auto;
    position: relative;
    z-index: 2;
  }

  .mem-cards {
    flex: 1;
    min-width: 0;
    display: flex;
    gap: 8px;
    overflow-x: auto;
  }

  .mem-card {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 6px 12px 6px 6px;
    border-radius: 12px;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--text);
    text-align: left;
    flex: none;
  }

  .mem-card:hover {
    border-color: var(--accent);
  }

  .mem-thumb {
    width: 40px;
    height: 40px;
    border-radius: 8px;
    overflow: hidden;
    background: var(--surface-2);
    flex: none;
  }

  .mem-thumb img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }

  .mem-info {
    display: flex;
    flex-direction: column;
    gap: 1px;
  }

  .mem-title {
    font-size: 13px;
    font-weight: 800;
    white-space: nowrap;
  }

  .mem-sub {
    font-size: 11px;
    color: var(--text-muted);
    white-space: nowrap;
  }

  .mem-dismiss {
    width: 26px;
    height: 26px;
    border-radius: 999px;
    border: 0;
    background: transparent;
    color: var(--text-muted);
    font-size: 16px;
    display: grid;
    place-items: center;
    flex: none;
  }

  .mem-dismiss:hover {
    background: var(--surface-2);
    color: var(--text);
  }
</style>
