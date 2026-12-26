import type { FolderSummary, MediaItem } from './types';

function localIsoDate(epochSecs: number): string {
  if (!epochSecs) return '';
  const d = new Date(epochSecs * 1000);
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, '0');
  const day = String(d.getDate()).padStart(2, '0');
  return `${y}-${m}-${day}`;
}

function localReadableDate(epochSecs: number): string {
  if (!epochSecs) return '';
  const d = new Date(epochSecs * 1000);
  return d
    .toLocaleDateString(undefined, {
      weekday: 'long',
      day: 'numeric',
      month: 'long',
      year: 'numeric',
    })
    .toLowerCase();
}

function localShortDate(epochSecs: number): string {
  if (!epochSecs) return '';
  const d = new Date(epochSecs * 1000);
  return d
    .toLocaleDateString(undefined, {
      day: 'numeric',
      month: 'short',
      year: 'numeric',
    })
    .toLowerCase();
}

/**
 * Matches a media item against a live, case-insensitive query supporting smart tokens:
 * `type:video`, `type:image`, `fav`, `today`, `week`, `pixel`, `screenshot`,
 * plus filename, folder path, extension, codec, and formatted dates.
 */
export function matchesMediaSearch(
  item: MediaItem,
  rawQuery: string,
  nowSecs = Math.floor(Date.now() / 1000),
): boolean {
  const trimmed = rawQuery.trim().toLowerCase();
  if (!trimmed) return true;

  const tokens = trimmed.split(/\s+/).filter(Boolean);
  const todayIso = localIsoDate(nowSecs);
  const weekCutoff = nowSecs - 7 * 86_400;

  let haystack: string | null = null;
  const getHaystack = () => {
    if (haystack === null) {
      haystack = [
        item.name,
        item.folder,
        item.ext,
        item.video_codec ?? '',
        localIsoDate(item.modified_at),
        localShortDate(item.modified_at),
        localReadableDate(item.modified_at),
      ]
        .join(' ')
        .toLowerCase();
    }
    return haystack;
  };

  for (const tok of tokens) {
    if (tok === 'type:video' || tok === 'type:videos') {
      if (item.kind !== 'video') return false;
      continue;
    }
    if (tok === 'type:image' || tok === 'type:images' || tok === 'type:photo' || tok === 'type:photos') {
      if (item.kind !== 'image') return false;
      continue;
    }
    if (tok === 'fav' || tok === 'is:fav' || tok === 'favorite' || tok === 'favorites') {
      if (!item.is_favorite) return false;
      continue;
    }
    if (tok === 'today') {
      if (localIsoDate(item.modified_at) !== todayIso) return false;
      continue;
    }
    if (tok === 'week') {
      if (!item.modified_at || item.modified_at < weekCutoff) return false;
      continue;
    }
    if (tok === 'pixel') {
      const lower = item.path.toLowerCase();
      if (!item.is_phone_recent && !lower.includes('pixel') && !lower.includes('pxl_')) {
        return false;
      }
      continue;
    }
    if (tok === 'screenshot' || tok === 'screenshots') {
      if (!item.is_screenshot) return false;
      continue;
    }

    if (!getHaystack().includes(tok)) {
      return false;
    }
  }
  return true;
}

export function matchesFolderSearch(folder: FolderSummary, rawQuery: string): boolean {
  const trimmed = rawQuery.trim().toLowerCase();
  if (!trimmed) return true;
  const hay = `${folder.name} ${folder.path}`.toLowerCase();
  return trimmed
    .split(/\s+/)
    .filter(Boolean)
    .every((tok) => hay.includes(tok));
}

export function fuzzyScore(text: string, query: string): number {
  const q = query.trim().toLowerCase();
  if (!q) return 1;
  const hay = text.toLowerCase();
  const idx = hay.indexOf(q);
  if (idx === 0) return 100 - Math.min(idx, 50);
  if (idx > 0) return 75 - Math.min(idx, 40);

  let qi = 0;
  let streak = 0;
  let score = 0;
  for (let i = 0; i < hay.length && qi < q.length; i++) {
    if (hay[i] === q[qi]) {
      qi++;
      streak++;
      score += 1 + streak;
    } else {
      streak = 0;
    }
  }
  return qi === q.length ? score : 0;
}
