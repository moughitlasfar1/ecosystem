<script lang="ts">
  import { formatBytes, formatDate, thumbUrl, type MediaItem } from '../lib/types';

  let {
    items,
    selectedIndex = -1,
    onOpen,
    onSelect,
    onToggleFavorite,
  }: {
    items: MediaItem[];
    selectedIndex?: number;
    onOpen: (index: number) => void;
    onSelect: (index: number) => void;
    onToggleFavorite: (path: string) => void;
  } = $props();

  let sortKey = $state<'name' | 'size_bytes' | 'modified_at'>('modified_at');
  let sortAsc = $state(false);

  function setSort(key: 'name' | 'size_bytes' | 'modified_at') {
    if (sortKey === key) {
      sortAsc = !sortAsc;
    } else {
      sortKey = key;
      sortAsc = key === 'name';
    }
  }

  let sorted = $derived(
    items
      .map((item, origIdx) => ({ item, origIdx }))
      .sort((a, b) => {
        const dir = sortAsc ? 1 : -1;
        if (sortKey === 'name') return a.item.name.localeCompare(b.item.name) * dir;
        return (a.item[sortKey] - b.item[sortKey]) * dir;
      }),
  );
</script>

<div class="list-wrap">
  <table>
    <thead>
      <tr>
        <th style="width: 52px;"></th>
        <th><button class="th-btn" onclick={() => setSort('name')}>Name</button></th>
        <th>Folder</th>
        <th>Dimensions</th>
        <th><button class="th-btn" onclick={() => setSort('size_bytes')}>Size</button></th>
        <th><button class="th-btn" onclick={() => setSort('modified_at')}>Modified</button></th>
        <th style="width: 48px;">Fav</th>
      </tr>
    </thead>
    <tbody>
      {#each sorted as row (row.item.path)}
        <tr
          class:selected={row.origIdx === selectedIndex}
          onclick={() => onSelect(row.origIdx)}
          ondblclick={() => onOpen(row.origIdx)}
        >
          <td>
            <img
              class="mini"
              src={thumbUrl(row.item.path, 'normal')}
              alt=""
              loading="lazy"
              decoding="async"
            />
          </td>
          <td class="name-cell">{row.item.name}</td>
          <td class="muted">{row.item.folder}</td>
          <td class="muted">
            {row.item.width > 0 ? `${row.item.width}×${row.item.height}` : row.item.ext.toUpperCase()}
          </td>
          <td class="muted">{formatBytes(row.item.size_bytes)}</td>
          <td class="muted">{formatDate(row.item.modified_at)}</td>
          <td>
            <button
              class="star"
              class:active={row.item.is_favorite}
              onclick={(e) => {
                e.stopPropagation();
                onToggleFavorite(row.item.path);
              }}
            >
              {row.item.is_favorite ? '★' : '☆'}
            </button>
          </td>
        </tr>
      {/each}
    </tbody>
  </table>
</div>

<style>
  .list-wrap {
    padding: 8px 16px 24px;
    overflow: auto;
  }

  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 13px;
  }

  th {
    text-align: left;
    padding: 10px 8px;
    border-bottom: 1px solid var(--outline);
    color: var(--ink-muted);
    font-weight: 700;
  }

  .th-btn {
    border: 0;
    background: transparent;
    color: inherit;
    font-weight: 700;
    padding: 0;
  }

  td {
    padding: 6px 8px;
    border-bottom: 1px solid color-mix(in srgb, var(--outline) 50%, transparent);
    vertical-align: middle;
  }

  tr {
    cursor: pointer;
  }

  tr:hover {
    background: var(--surface);
  }

  tr.selected {
    background: var(--accent-soft);
  }

  .mini {
    width: 40px;
    height: 30px;
    object-fit: cover;
    border-radius: 6px;
    display: block;
    background: var(--surface-alt);
  }

  .name-cell {
    font-weight: 600;
  }

  .muted {
    color: var(--ink-muted);
  }

  .star {
    border: 0;
    background: transparent;
    color: var(--ink-muted);
    font-size: 16px;
  }

  .star.active {
    color: #f5bf5b;
  }
</style>
