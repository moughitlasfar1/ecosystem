<script lang="ts">
  import { formatBytes, thumbUrl, type DuplicateGroup } from '../lib/types';

  let {
    groups,
    scanning = false,
    includePerceptual = false,
    onTogglePerceptual,
    onRescan,
    onTrashSelected,
    onUndo,
    canUndo = false,
    onClose,
  }: {
    groups: DuplicateGroup[];
    scanning?: boolean;
    includePerceptual?: boolean;
    onTogglePerceptual: (val: boolean) => void;
    onRescan: () => void;
    onTrashSelected: (paths: string[]) => void;
    onUndo: () => void;
    canUndo?: boolean;
    onClose: () => void;
  } = $props();

  let selected = $state<Set<string>>(new Set());

  function selectNonBest() {
    const next = new Set<string>();
    for (const g of groups) {
      for (const item of g.items) {
        if (!item.is_best) next.add(item.path);
      }
    }
    selected = next;
  }

  function togglePath(path: string) {
    const next = new Set(selected);
    if (next.has(path)) next.delete(path);
    else next.add(path);
    selected = next;
  }

  let totalReclaim = $derived(
    groups.reduce((acc, g) => acc + g.reclaimable_bytes, 0),
  );
</script>

<div class="backdrop" role="dialog" aria-modal="true" aria-label="Duplicate Finder">
  <div class="modal">
    <header class="head">
      <div>
        <h2>Safe Duplicate Finder & Cleaner</h2>
        <p class="sub">
          {groups.length} group{groups.length === 1 ? '' : 's'} · {formatBytes(totalReclaim)} reclaimable (moved to Trash, never hard-deleted)
        </p>
      </div>
      <button class="icon-btn" onclick={onClose}>✕</button>
    </header>

    <div class="controls">
      <label class="toggle">
        <input
          type="checkbox"
          checked={includePerceptual}
          onchange={(e) => onTogglePerceptual((e.target as HTMLInputElement).checked)}
        />
        Include similar photos (dHash64)
      </label>
      <div class="spacer"></div>
      <button class="btn" disabled={scanning} onclick={onRescan}>
        {scanning ? 'Scanning…' : 'Rescan'}
      </button>
      <button class="btn" onclick={selectNonBest} disabled={groups.length === 0}>
        Select Non-Best
      </button>
      {#if canUndo}
        <button class="btn" onclick={onUndo}>Undo Trash</button>
      {/if}
      <button
        class="btn btn-danger"
        disabled={selected.size === 0}
        onclick={() => {
          onTrashSelected(Array.from(selected));
          selected = new Set();
        }}
      >
        Trash Selected ({selected.size})
      </button>
    </div>

    <div class="body">
      {#if scanning}
        <div class="empty">Hashing candidates (size → 64 KB xxh3 → full xxh3)…</div>
      {:else if groups.length === 0}
        <div class="empty">No duplicates found in your library.</div>
      {:else}
        {#each groups as g (g.group_id)}
          <section class="group">
            <div class="group-head">
              <span class="badge" class:sim={g.kind === 'similar'}>
                {g.kind === 'exact' ? 'EXACT MATCH' : 'SIMILAR'}
              </span>
              <span class="sub">{formatBytes(g.reclaimable_bytes)} reclaimable</span>
            </div>
            <div class="items">
              {#each g.items as item (item.path)}
                <label class="item" class:best={item.is_best}>
                  <input
                    type="checkbox"
                    checked={selected.has(item.path)}
                    onchange={() => togglePath(item.path)}
                  />
                  <img src={thumbUrl(item.path, 'normal')} alt="" loading="lazy" />
                  <div class="info">
                    <div class="row">
                      <strong>{item.name}</strong>
                      {#if item.is_best}
                        <span class="best-badge">BEST COPY</span>
                      {/if}
                    </div>
                    <div class="sub">{item.folder}</div>
                    <div class="sub">
                      {item.width > 0 ? `${item.width}×${item.height} · ` : ''}{formatBytes(item.size_bytes)}
                    </div>
                  </div>
                </label>
              {/each}
            </div>
          </section>
        {/each}
      {/if}
    </div>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 90;
    background: rgba(8, 9, 14, 0.78);
    display: grid;
    place-items: center;
    padding: 20px;
  }

  .modal {
    width: min(920px, 100%);
    max-height: 88vh;
    background: var(--surface);
    border: 1px solid var(--outline);
    border-radius: var(--radius-lg);
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .head {
    display: flex;
    justify-content: space-between;
    align-items: center;
    padding: 16px 20px;
    border-bottom: 1px solid var(--outline);
  }

  h2 {
    margin: 0;
    font-size: 17px;
  }

  .sub {
    margin: 2px 0 0;
    font-size: 12px;
    color: var(--ink-muted);
  }

  .controls {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 12px 20px;
    border-bottom: 1px solid var(--outline);
    flex-wrap: wrap;
  }

  .toggle {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 13px;
  }

  .spacer {
    flex: 1;
  }

  .body {
    flex: 1;
    overflow: auto;
    padding: 16px 20px;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .group {
    background: var(--surface-alt);
    border: 1px solid var(--outline);
    border-radius: var(--radius-md);
    padding: 12px;
  }

  .group-head {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 10px;
  }

  .badge {
    font-size: 10px;
    font-weight: 800;
    padding: 2px 8px;
    border-radius: 6px;
    background: var(--accent-soft);
    color: var(--accent);
  }

  .badge.sim {
    background: #3b2e19;
    color: #f5bf5b;
  }

  .items {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .item {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px;
    border-radius: var(--radius-sm);
    background: var(--surface);
    border: 1px solid var(--outline);
    cursor: pointer;
  }

  .item.best {
    border-color: var(--ok);
  }

  .item img {
    width: 56px;
    height: 42px;
    object-fit: cover;
    border-radius: 6px;
    flex: none;
  }

  .info {
    min-width: 0;
    flex: 1;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .best-badge {
    font-size: 10px;
    font-weight: 800;
    padding: 1px 6px;
    border-radius: 6px;
    background: #173629;
    color: var(--ok);
  }

  .empty {
    padding: 40px 20px;
    text-align: center;
    color: var(--ink-muted);
  }
</style>
