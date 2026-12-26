<script lang="ts">
  let {
    currentName,
    index,
    total,
    playing,
    intervalSecs,
    onPrev,
    onNext,
    onTogglePlay,
    onChangeInterval,
    onStop,
  }: {
    currentName: string;
    index: number;
    total: number;
    playing: boolean;
    intervalSecs: 5 | 10 | 30;
    onPrev: () => void;
    onNext: () => void;
    onTogglePlay: () => void;
    onChangeInterval: (secs: 5 | 10 | 30) => void;
    onStop: () => void;
  } = $props();
</script>

<div class="tv-bar" role="region" aria-label="TV Ambient Slideshow">
  <span class="tv-badge">TV</span>
  <span class="tv-status" title={currentName}>
    <strong>{index + 1} / {total}</strong> · {currentName}
  </span>

  <div class="tv-controls">
    <button class="tv-btn" onclick={onPrev} title="Previous" aria-label="Previous slide">‹</button>
    <button class="tv-btn primary" onclick={onTogglePlay} title={playing ? 'Pause' : 'Play'} aria-label={playing ? 'Pause' : 'Play'}>
      {#if playing}
        <svg width="13" height="13" viewBox="0 0 24 24" fill="currentColor"><rect x="6" y="4" width="4" height="16" rx="1" /><rect x="14" y="4" width="4" height="16" rx="1" /></svg>
      {:else}
        <svg width="13" height="13" viewBox="0 0 24 24" fill="currentColor"><polygon points="6 4 20 12 6 20 6 4" /></svg>
      {/if}
    </button>
    <button class="tv-btn" onclick={onNext} title="Next" aria-label="Next slide">›</button>
  </div>

  <div class="seg-pill">
    {#each [5, 10, 30] as const as s}
      <button
        class={intervalSecs === s ? 'seg-item active' : 'seg-item'}
        onclick={() => onChangeInterval(s)}
      >{s}s</button>
    {/each}
  </div>

  <button class="pill-btn stop-btn" onclick={onStop}>Stop</button>
</div>

<style>
  .tv-bar {
    position: fixed;
    bottom: 18px;
    left: 50%;
    transform: translateX(-50%);
    z-index: 115;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 7px 12px;
    border-radius: 999px;
    background: var(--surface);
    border: 1px solid var(--border);
    box-shadow: 0 12px 32px rgba(0, 0, 0, 0.3);
    max-width: calc(100vw - 32px);
  }

  .tv-badge {
    font-size: 10px;
    font-weight: 900;
    padding: 3px 7px;
    border-radius: 999px;
    background: var(--accent);
    color: var(--accent-ink);
    flex: none;
  }

  .tv-status {
    font-size: 12px;
    color: var(--text);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    max-width: 240px;
  }

  .tv-controls {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .tv-btn {
    width: 28px;
    height: 28px;
    border-radius: 999px;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--text);
    display: grid;
    place-items: center;
    font-size: 15px;
    padding: 0;
  }

  .tv-btn.primary {
    background: var(--accent);
    color: var(--accent-ink);
    border-color: transparent;
  }

  .stop-btn {
    padding: 4px 10px;
    font-size: 12px;
    color: var(--remove-ink);
  }
</style>
