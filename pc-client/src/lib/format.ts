const NUMERIC_OR_PCT_RE = /^[\s+-]*\d[\d.,\s]*%?$/;

/**
 * Truncates long filenames, URLs, and cryptographic hashes in the middle
 * (e.g. `ecosystem…v1.9.apk`, `ed25519…8f4c.pub`). Never truncates numbers or percentages.
 */
export function middleTruncate(value: string, maxChars = 28): string {
  const raw = value.trim();
  if (!raw || raw.length <= maxChars || NUMERIC_OR_PCT_RE.test(raw)) {
    return raw;
  }
  const budget = Math.max(8, maxChars - 1);

  // Preserve file extension cleanly when truncating filenames
  const lastSlash = Math.max(raw.lastIndexOf('/'), raw.lastIndexOf('\\'));
  const basename = lastSlash >= 0 ? raw.slice(lastSlash + 1) : raw;
  const dotIdx = basename.lastIndexOf('.');
  if (dotIdx > 0 && dotIdx < basename.length - 1 && basename.length - dotIdx <= 8) {
    const ext = basename.slice(dotIdx);
    const tailLen = Math.min(Math.max(ext.length + 3, Math.floor(budget * 0.38)), budget - 4);
    const headLen = budget - tailLen;
    return `${raw.slice(0, headLen)}…${raw.slice(raw.length - tailLen)}`;
  }

  const headLen = Math.ceil(budget * 0.56);
  const tailLen = budget - headLen;
  return `${raw.slice(0, headLen)}…${raw.slice(raw.length - tailLen)}`;
}

/**
 * Formats a clipboard preview cleanly, applying middle truncation to URLs, paths,
 * or long unbroken tokens (hashes/filenames).
 */
export function formatClipText(preview: string, isUrl: boolean, maxChars = 34): string {
  const clean = preview.replace(/\s+/g, ' ').trim();
  if (!clean) return '';
  if (clean.length <= maxChars) return clean;
  const looksLikePathOrToken =
    isUrl ||
    clean.startsWith('/') ||
    clean.startsWith('~/') ||
    clean.startsWith('file://') ||
    !clean.includes(' ');
  if (looksLikePathOrToken) {
    return middleTruncate(clean, maxChars);
  }
  // Check if it contains a long unbroken token (e.g. embedded filename or hash)
  const parts = clean.split(' ');
  const truncatedParts = parts.map((part) => (part.length >= 22 ? middleTruncate(part, 20) : part));
  const joined = truncatedParts.join(' ');
  return joined.length <= maxChars ? joined : middleTruncate(joined, maxChars);
}

/**
 * Middle-truncates an Ed25519 key or fingerprint without dropping prefix/suffix entropy.
 */
export function formatKeyMiddle(raw?: string | null, maxChars = 18): string {
  if (!raw) return 'ed25519…----';
  const clean = raw.trim();
  if (clean.length <= maxChars) return clean;
  return middleTruncate(clean, maxChars);
}
