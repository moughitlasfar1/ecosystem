<script lang="ts">
  import { formatShortDate, thumbUrl, type FolderSummary } from '../lib/types';

  let {
    folders,
    phoneRecentsCount,
    onOpenFolder,
    onOpenRecents,
  }: {
    folders: FolderSummary[];
    phoneRecentsCount: number;
    onOpenFolder: (folderPath: string) => void;
    onOpenRecents: () => void;
  } = $props();
</script>

<div class="folders">
  <div
    class="folder-card"
    role="button"
    tabindex="0"
    onclick={onOpenRecents}
    onkeydown={(e) => {
      if (e.key === 'Enter' || e.key === ' ') onOpenRecents();
    }}
  >
    <div class="cover recents-cover">
      <svg width="34" height="34" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8">
        <rect x="7" y="2" width="10" height="20" rx="2.5" />
        <line x1="11" y1="18" x2="13" y2="18" />
      </svg>
    </div>
    <div class="title">Phone Recents</div>
    <div class="sub">{phoneRecentsCount} photo{phoneRecentsCount === 1 ? '' : 's'}</div>
  </div>

  {#each folders as f (f.path)}
    <div
      class="folder-card"
      role="button"
      tabindex="0"
      onclick={() => onOpenFolder(f.path)}
      onkeydown={(e) => {
        if (e.key === 'Enter' || e.key === ' ') onOpenFolder(f.path);
      }}
    >
      <div class="cover">
        {#if f.cover_path}
          <img src={thumbUrl(f.cover_path, 'large')} alt="" loading="lazy" decoding="async" />
        {/if}
      </div>
      <div class="title" title={f.path}>{f.name}</div>
      <div class="sub">{f.count} item{f.count === 1 ? '' : 's'} · {formatShortDate(f.latest_modified_at)}</div>
    </div>
  {/each}
</div>

<style>
  .folders {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(195px, 1fr));
    gap: 16px;
    padding: 12px 16px 24px;
    align-content: start;
  }

  .folder-card {
    cursor: pointer;
    outline: none;
  }

  .cover {
    aspect-ratio: 1 / 1;
    border-radius: 12px;
    overflow: hidden;
    background: var(--surface-alt);
    border: 1px solid var(--hairline);
    display: grid;
    place-items: center;
  }

  .folder-card:hover .cover {
    border-color: var(--accent);
  }

  .recents-cover {
    background: var(--accent-soft);
    color: var(--accent);
  }

  img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }

  .title {
    margin-top: 8px;
    font-size: 13px;
    font-weight: 700;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .sub {
    margin-top: 1px;
    font-size: 12px;
    color: var(--ink-muted);
  }
</style>
