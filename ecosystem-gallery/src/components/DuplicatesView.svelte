<script lang="ts">
  import { formatBytes, thumbUrl, type DuplicateGroup } from '../lib/types';

  let {
    groups,
    scanning = false,
    includePerceptual = false,
    canUndo = false,
    onTogglePerceptual,
    onRescan,
    onCleanUp,
    onUndo,
  }: {
    groups: DuplicateGroup[];
    scanning?: boolean;
    includePerceptual?: boolean;
    canUndo?: boolean;
    onTogglePerceptual: (val: boolean) => void;
    onRescan: () => void;
    onCleanUp: (paths: string[]) => void;
    onUndo: () => void;
  } = $props();

  let keepSet = $state<Set<string>>(new Set());

  $effect(() => {
    const next = new Set<string>();
    for (const g of groups) {
      for (const item of g.items) {
        if (item.is_best) next.add(item.path);
      }
    }
    keepSet = next;
  });

  function toggleKeep(path: string) {
    const next = new Set(keepSet);
    if (next.has(path)) next.delete(path);
    else next.add(path);
    keepSet = next;
  }

  let totalPhotos = $derived(groups.reduce((acc, g) => acc + g.items.length, 0));
  let toRemovePaths = $derived(
    groups.flatMap((g) => g.items.filter((i) => !keepSet.has(i.path)).map((i) => i.path)),
  );
  let reclaimBytes = $derived(
    groups.reduce(
      (acc, g) =>
        acc + g.items.filter((i) => !keepSet.has(i.path)).reduce((s, i) => s + i.size_bytes, 0),
      0,
    ),
  );
</script>

<div class="dup-page">
  <div class="dup-header">
    <div>
      <h2>
        {#if scanning}
          Scanning for duplicates…
        {:else}
          {totalPhotos} item{totalPhotos === 1 ? '' : 's'} in {groups.length} group{groups.length === 1 ? '' : 's'}
        {/if}
      </h2>
      {#if !scanning && groups.length > 0}
        <p class="sub">{formatBytes(reclaimBytes)} will move safely to Trash. Nothing is deleted permanently.</p>
      {/if}
    </div>
    <div class="header-actions">
      <label class="sim-toggle">
        <input
          type="checkbox"
          checked={includePerceptual}
          onchange={(e) => onTogglePerceptual((e.target as HTMLInputElement).checked)}
        />
        Similar (dHash64)
      </label>
      <button class="pill-btn" disabled={scanning} onclick={onRescan}>Rescan</button>
      {#if canUndo}
        <button class="pill-btn" onclick={onUndo}>Undo</button>
      {/if}
      <button
        class="pill-btn primary"
        disabled={scanning || toRemovePaths.length === 0}
        onclick={() => onCleanUp(toRemovePaths)}
      >
        Clean Up
      </button>
    </div>
  </div>

  {#if scanning}
    <div class="empty">Hashing candidates (size → 64 KB xxh3 → full xxh3)…</div>
  {:else if groups.length === 0}
    <div class="empty">
      <h3>No duplicates found</h3>
      <p>Your library looks clean. Try enabling "Similar (dHash64)" to catch resized copies.</p>
    </div>
  {:else}
    <div class="rows">
      {#each groups as g (g.group_id)}
        <div class="group">
          {#each g.items as item (item.path)}
            <button
              class={keepSet.has(item.path) ? 'dup-row keep' : 'dup-row remove'}
              onclick={() => toggleKeep(item.path)}
              title="Click to toggle Keep / Remove"
            >
              <img src={thumbUrl(item.path, 'normal')} alt="" loading="lazy" decoding="async" />
              <div class="info">
                <div class="name">{item.name}</div>
                <div class="meta">
                  {formatBytes(item.size_bytes)}{item.is_best ? ' · best copy' : ''}{g.kind === 'similar' ? ' · similar' : ''}
                </div>
              </div>
              <span class={keepSet.has(item.path) ? 'badge-keep' : 'badge-remove'}>
                {keepSet.has(item.path) ? 'Keep' : 'Remove'}
              </span>
            </button>
          {/each}
        </div>
      {/each}
    </div>
  {/if}
</div>

<style>
  .dup-page {
    padding: 12px 18px 28px;
  }

  .dup-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-bottom: 14px;
    flex-wrap: wrap;
  }

  h2 {
    margin: 0;
    font-size: 17px;
    font-weight: 800;
  }

  .sub {
    margin: 3px 0 0;
    font-size: 12px;
    color: var(--ink-muted);
  }

  .header-actions {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .sim-toggle {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
    color: var(--ink-muted);
    font-weight: 600;
  }

  .rows {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .group {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .dup-row {
    width: 100%;
    text-align: left;
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 10px 14px;
    border-radius: 12px;
    border: 1px solid var(--hairline);
    background: var(--surface);
    color: var(--ink);
  }

  .dup-row:hover {
    filter: brightness(0.98);
  }

  .dup-row.keep {
    background: var(--keep-bg);
    border-color: color-mix(in srgb, var(--keep-ink) 28%, transparent);
  }

  img {
    width: 46px;
    height: 46px;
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
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .meta {
    margin-top: 2px;
    font-size: 12px;
    color: var(--ink-muted);
  }

  .badge-keep {
    font-size: 13px;
    font-weight: 800;
    color: var(--keep-ink);
    padding: 4px 8px;
  }

  .badge-remove {
    font-size: 13px;
    font-weight: 700;
    color: var(--remove-ink);
    padding: 4px 8px;
  }

  .empty {
    padding: 80px 24px;
    text-align: center;
    color: var(--ink-muted);
  }

  .empty h3 {
    color: var(--ink);
    margin: 0 0 6px;
  }
</style>
