<script lang="ts">
  import { formatDate, thumbUrl, type FolderSummary } from '../lib/types';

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
    class="folder-card recents-card"
    role="button"
    tabindex="0"
    onclick={onOpenRecents}
    onkeydown={(e) => {
      if (e.key === 'Enter' || e.key === ' ') onOpenRecents();
    }}
  >
    <div class="cover recents-cover">📱</div>
    <div class="info">
      <div class="title">Phone Recents</div>
      <div class="sub">{phoneRecentsCount} incoming photo{phoneRecentsCount === 1 ? '' : 's'}</div>
    </div>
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
        {:else}
          📁
        {/if}
      </div>
      <div class="info">
        <div class="title" title={f.path}>{f.name}</div>
        <div class="sub">{f.count} item{f.count === 1 ? '' : 's'} · {formatDate(f.latest_modified_at)}</div>
      </div>
    </div>
  {/each}
</div>

<style>
  .folders {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
    gap: 14px;
    padding: 16px;
    align-content: start;
  }

  .folder-card {
    background: var(--surface);
    border: 1px solid var(--outline);
    border-radius: var(--radius-md);
    overflow: hidden;
    cursor: pointer;
  }

  .folder-card:hover {
    border-color: var(--accent);
  }

  .recents-card {
    border-color: color-mix(in srgb, var(--accent) 50%, var(--outline));
  }

  .cover {
    aspect-ratio: 16 / 10;
    background: var(--surface-alt);
    display: grid;
    place-items: center;
    font-size: 36px;
    overflow: hidden;
  }

  .recents-cover {
    background: var(--accent-soft);
  }

  img {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }

  .info {
    padding: 10px 12px 12px;
  }

  .title {
    font-weight: 700;
    font-size: 14px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .sub {
    margin-top: 2px;
    font-size: 12px;
    color: var(--ink-muted);
  }
</style>
