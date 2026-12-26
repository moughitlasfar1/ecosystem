<script lang="ts">
  import { onMount } from 'svelte';
  import { fuzzyScore } from '../lib/search';
  import { ACCENTS, THEMES } from '../lib/theme';
  import { folderBaseName, type AccentId, type SidebarSection, type ThemeMode } from '../lib/types';

  interface PaletteItem {
    id: string;
    category: 'View' | 'Action' | 'Folder' | 'Theme' | 'Accent';
    label: string;
    hint?: string;
    color?: string;
    run: () => void;
  }

  let {
    folders,
    canCompare = false,
    hasActiveItem = false,
    onClose,
    onOpenSection,
    onSelectTheme,
    onSelectAccent,
    onAction,
  }: {
    folders: string[];
    canCompare?: boolean;
    hasActiveItem?: boolean;
    onClose: () => void;
    onOpenSection: (section: SidebarSection, folder?: string | null) => void;
    onSelectTheme: (mode: ThemeMode) => void;
    onSelectAccent: (accent: AccentId) => void;
    onAction: (
      action:
        | 'settings'
        | 'toggle_theme'
        | 'duplicates'
        | 'clear_cache'
        | 'upload_status'
        | 'cast_current'
        | 'start_tv_slideshow'
        | 'compare'
        | 'refresh',
    ) => void;
  } = $props();

  let query = $state('');
  let activeIdx = $state(0);
  let inputEl = $state<HTMLInputElement | null>(null);

  let allItems = $derived.by((): PaletteItem[] => {
    const out: PaletteItem[] = [
      // Views
      { id: 'v:lib', category: 'View', label: 'Library', hint: 'All media', run: () => onOpenSection('library') },
      { id: 'v:fav', category: 'View', label: 'Favorites', hint: 'Starred items', run: () => onOpenSection('favorites') },
      { id: 'v:vid', category: 'View', label: 'Videos', hint: 'Video files only', run: () => onOpenSection('videos') },
      { id: 'v:rec', category: 'View', label: 'Recents', hint: 'From Pixel / Phone', run: () => onOpenSection('recents') },
      { id: 'v:dup', category: 'View', label: 'Duplicates', hint: 'Clean duplicate copies', run: () => onOpenSection('duplicates') },
      // Actions
      { id: 'a:settings', category: 'Action', label: 'Open Settings', hint: 'Ctrl+,', run: () => onAction('settings') },
      { id: 'a:toggle-theme', category: 'Action', label: 'Toggle Theme (Light / Dark)', hint: 'Switch mode', run: () => onAction('toggle_theme') },
      { id: 'a:dups', category: 'Action', label: 'Find Duplicates', hint: 'Run hash scan', run: () => onAction('duplicates') },
      { id: 'a:cache', category: 'Action', label: 'Clear Thumbnail Cache', hint: 'Free disk cache', run: () => onAction('clear_cache') },
      { id: 'a:gphotos', category: 'Action', label: 'Google Photos Sync Status', hint: 'Show status', run: () => onAction('upload_status') },
      { id: 'a:refresh', category: 'Action', label: 'Refresh Library', hint: 'Rescan folders', run: () => onAction('refresh') },
      { id: 'a:slideshow', category: 'Action', label: 'Start TV Slideshow', hint: 'Shift+C', run: () => onAction('start_tv_slideshow') },
    ];
    if (hasActiveItem) {
      out.push({
        id: 'a:cast',
        category: 'Action',
        label: 'Cast Current to TV',
        hint: 'C',
        run: () => onAction('cast_current'),
      });
    }
    if (canCompare) {
      out.push({
        id: 'a:compare',
        category: 'Action',
        label: 'Compare Selected Side-by-Side',
        hint: 'V',
        run: () => onAction('compare'),
      });
    }

    for (const f of folders) {
      out.push({
        id: `f:${f}`,
        category: 'Folder',
        label: folderBaseName(f),
        hint: f,
        run: () => onOpenSection('folder', f),
      });
    }
    for (const t of THEMES) {
      out.push({
        id: `t:${t.id}`,
        category: 'Theme',
        label: `Theme: ${t.label}`,
        hint: t.isLight ? 'Light' : 'Dark style',
        color: t.bg,
        run: () => onSelectTheme(t.id),
      });
    }
    out.push({
      id: 'ac:auto',
      category: 'Accent',
      label: 'Accent: Auto (System / Ecosystem)',
      hint: 'Dynamic',
      color: '#3b82f6',
      run: () => onSelectAccent('auto'),
    });
    for (const a of ACCENTS) {
      out.push({
        id: `ac:${a.id}`,
        category: 'Accent',
        label: `Accent: ${a.label}`,
        hint: a.color,
        color: a.color,
        run: () => onSelectAccent(a.id),
      });
    }
    return out;
  });

  let results = $derived.by(() => {
    const q = query.trim();
    if (!q) return allItems.slice(0, 36);
    return allItems
      .map((item) => ({
        item,
        score: Math.max(
          fuzzyScore(item.label, q),
          fuzzyScore(`${item.category} ${item.hint ?? ''}`, q) * 0.7,
        ),
      }))
      .filter((x) => x.score > 0)
      .sort((a, b) => b.score - a.score)
      .slice(0, 40)
      .map((x) => x.item);
  });

  $effect(() => {
    void results.length;
    if (activeIdx >= results.length) activeIdx = 0;
  });

  function runItem(item: PaletteItem) {
    onClose();
    item.run();
  }

  function handleKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      onClose();
    } else if (e.key === 'ArrowDown') {
      e.preventDefault();
      if (results.length > 0) activeIdx = (activeIdx + 1) % results.length;
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      if (results.length > 0) activeIdx = (activeIdx - 1 + results.length) % results.length;
    } else if (e.key === 'Enter') {
      e.preventDefault();
      const target = results[activeIdx];
      if (target) runItem(target);
    }
  }

  onMount(() => {
    inputEl?.focus();
    window.addEventListener('keydown', handleKeydown);
    return () => window.removeEventListener('keydown', handleKeydown);
  });
</script>

<div class="cp-backdrop" role="dialog" aria-modal="true" aria-label="Command Palette" onclick={(e) => { if (e.target === e.currentTarget) onClose(); }} onkeydown={() => {}} tabindex="-1">
  <div class="cp-box">
    <div class="cp-input-row">
      <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><circle cx="11" cy="11" r="7" /><line x1="21" y1="21" x2="16.65" y2="16.65" /></svg>
      <input
        bind:this={inputEl}
        type="text"
        placeholder="Jump to view, folder, theme, accent, or action…"
        bind:value={query}
      />
      <kbd>Esc</kbd>
    </div>

    <div class="cp-list">
      {#if results.length === 0}
        <div class="cp-empty">No matching commands for “{query}”</div>
      {:else}
        {#each results as item, i (item.id)}
          <button
            class={i === activeIdx ? 'cp-row active' : 'cp-row'}
            onmouseenter={() => (activeIdx = i)}
            onclick={() => runItem(item)}
          >
            {#if item.color}
              <span class="cp-dot" style={`background:${item.color};`}></span>
            {:else}
              <span class="cp-cat">{item.category}</span>
            {/if}
            <span class="cp-label">{item.label}</span>
            {#if item.hint}
              <span class="cp-hint">{item.hint}</span>
            {/if}
          </button>
        {/each}
      {/if}
    </div>
  </div>
</div>

<style>
  .cp-backdrop {
    position: fixed;
    inset: 0;
    z-index: 160;
    background: rgba(8, 10, 16, 0.62);
    display: flex;
    justify-content: center;
    align-items: flex-start;
    padding: 10vh 16px 24px;
  }

  .cp-box {
    width: min(600px, 100%);
    max-height: 70vh;
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 16px;
    box-shadow: 0 24px 64px rgba(0, 0, 0, 0.42);
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .cp-input-row {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 12px 14px;
    border-bottom: 1px solid var(--border);
    color: var(--text-muted);
  }

  .cp-input-row input {
    flex: 1;
    border: 0;
    outline: none;
    background: transparent;
    color: var(--text);
    font-size: 14px;
    font-weight: 600;
  }

  kbd {
    font-size: 10px;
    font-weight: 800;
    padding: 2px 6px;
    border-radius: 5px;
    background: var(--surface);
    border: 1px solid var(--border);
    color: var(--text-muted);
  }

  .cp-list {
    overflow-y: auto;
    padding: 6px;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .cp-row {
    width: 100%;
    border: 0;
    background: transparent;
    color: var(--text);
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 9px 10px;
    border-radius: 9px;
    text-align: left;
    font-size: 13px;
  }

  .cp-row.active {
    background: var(--accent-soft);
    color: var(--accent);
  }

  .cp-cat {
    font-size: 10px;
    font-weight: 800;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    padding: 2px 6px;
    border-radius: 5px;
    background: var(--surface-2);
    color: var(--text-muted);
    min-width: 52px;
    text-align: center;
    flex: none;
  }

  .cp-dot {
    width: 14px;
    height: 14px;
    border-radius: 999px;
    border: 1px solid var(--border);
    flex: none;
    margin: 0 19px;
  }

  .cp-label {
    font-weight: 600;
    min-width: 0;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .cp-hint {
    margin-left: auto;
    font-size: 11px;
    color: var(--text-muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    max-width: 210px;
  }

  .cp-empty {
    padding: 28px 16px;
    text-align: center;
    font-size: 13px;
    color: var(--text-muted);
  }
</style>
