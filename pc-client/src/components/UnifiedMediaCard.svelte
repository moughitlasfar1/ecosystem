<script lang="ts">
  import type { MediaStateInfo } from '../lib/types';
  import type { TargetDevice } from './DeviceStrip.svelte';

  let {
    target,
    targetLabel,
    media,
    online,
    onAction,
    onVolumeChange,
    onSeek,
    onHandoff,
  }: {
    target: TargetDevice;
    targetLabel: string;
    media: MediaStateInfo | null;
    online: boolean;
    onAction: (action: 'previous' | 'play_pause' | 'next' | 'volume_mute' | 'rewind' | 'fast_forward') => void;
    onVolumeChange: (volume: number) => void;
    onSeek: (positionMs: number) => void;
    onHandoff?: (toTarget: 'pc' | 'phone' | 'tv') => void;
  } = $props();

  let dragVolume = $state<number | null>(null);
  let scrubPosMs = $state<number | null>(null);
  let nowMs = $state(Date.now());
  let lastSendTs = 0;

  const isPlaying = $derived(media?.status === 'playing');

  $effect(() => {
    if (!isPlaying) return;
    const t = setInterval(() => {
      if (scrubPosMs === null) nowMs = Date.now();
    }, 1000);
    return () => clearInterval(t);
  });

  let basePosMs = $state(0);
  let syncedAtMs = $state<number | null>(null);
  let lastTrackKey = '';

  $effect(() => {
    const key = `${target}|${media?.player ?? ''}|${media?.title ?? ''}`;
    const pos = media?.position_ms;
    const playing = media?.status === 'playing';
    if (key !== lastTrackKey) {
      lastTrackKey = key;
      scrubPosMs = null;
    }
    if (typeof pos === 'number' && Number.isFinite(pos) && pos >= 0) {
      basePosMs = pos;
      syncedAtMs = playing ? Date.now() : null;
      nowMs = Date.now();
    } else if (!playing) {
      syncedAtMs = null;
    }
  });

  const durationMs = $derived(
    typeof media?.duration_ms === 'number' && media.duration_ms > 0 ? media.duration_ms : 0,
  );
  const canSeek = $derived(
    online &&
      media?.status !== 'stopped' &&
      Boolean(media?.title?.trim()) &&
      durationMs > 0 &&
      (media?.can_seek ?? true),
  );
  const livePosMs = $derived.by(() => {
    if (scrubPosMs !== null) return scrubPosMs;
    let p = basePosMs;
    if (isPlaying && syncedAtMs !== null) {
      p += Math.max(0, nowMs - syncedAtMs);
    }
    return durationMs > 0 ? Math.min(durationMs, Math.max(0, p)) : Math.max(0, p);
  });

  function formatTime(ms: number): string {
    const total = Math.floor(Math.max(0, ms) / 1000);
    const m = Math.floor(total / 60);
    const s = total % 60;
    return `${m}:${s.toString().padStart(2, '0')}`;
  }

  function handleSeekInput(e: Event) {
    scrubPosMs = Number((e.currentTarget as HTMLInputElement).value);
  }

  function handleSeekCommit(e: Event) {
    const pos = Math.round(Number((e.currentTarget as HTMLInputElement).value));
    scrubPosMs = null;
    basePosMs = pos;
    syncedAtMs = isPlaying ? Date.now() : null;
    onSeek(pos);
  }
  const isMuted = $derived(Boolean(media?.muted));
  const titleText = $derived.by(() => {
    const raw = media?.title?.trim();
    if (raw && media?.status !== 'stopped') return raw;
    return online ? 'Nothing playing' : `${targetLabel} offline`;
  });
  const subtitleText = $derived.by(() => {
    if (!online) return 'Waiting to reconnect';
    if (media?.status === 'stopped' || !media?.title?.trim()) {
      return `${targetLabel} media ready`;
    }
    const parts = [media.artist?.trim(), media.player?.trim()].filter(Boolean);
    return parts.join(' · ') || targetLabel;
  });

  const currentVolumePct = $derived.by(() => {
    if (dragVolume !== null) return Math.round(dragVolume * 100);
    if (typeof media?.volume === 'number' && Number.isFinite(media.volume)) {
      return Math.round(Math.max(0, Math.min(1, media.volume)) * 100);
    }
    return 50;
  });

  function handleSliderInput(e: Event) {
    const val = Number((e.currentTarget as HTMLInputElement).value) / 100;
    const clamped = Math.max(0, Math.min(1, val));
    dragVolume = clamped;
    const now = performance.now();
    if (now - lastSendTs >= 45) {
      lastSendTs = now;
      onVolumeChange(clamped);
    }
  }

  function handleSliderCommit(e: Event) {
    const val = Number((e.currentTarget as HTMLInputElement).value) / 100;
    const clamped = Math.max(0, Math.min(1, val));
    dragVolume = null;
    onVolumeChange(clamped);
  }
</script>

<section class="media-card" aria-label={`Media controls for ${targetLabel}`} data-target={target}>
  <div class="media-header">
    <div class="media-meta">
      <div class="media-eyebrow">{targetLabel}</div>
      <div class="media-title" dir="auto">{titleText}</div>
      <div class="media-sub" dir="auto">{subtitleText}</div>
    </div>

    <div class="eq" class:active={isPlaying} aria-hidden="true">
      <span class="eq-bar b1"></span>
      <span class="eq-bar b2"></span>
      <span class="eq-bar b3"></span>
    </div>
  </div>

  {#if canSeek}
    <div class="seek-wrap">
      <input
        type="range"
        min="0"
        max={durationMs}
        step="500"
        value={Math.round(livePosMs)}
        class="seek-slider"
        aria-label={`Seek ${targetLabel} playback`}
        oninput={handleSeekInput}
        onchange={handleSeekCommit}
      />
      <div class="seek-times">
        <span>{formatTime(livePosMs)}</span>
        <span>{formatTime(durationMs)}</span>
      </div>
    </div>
  {/if}

  <div class="transport-row">
    <button
      type="button"
      class="transport-btn"
      onclick={() => onAction('previous')}
      disabled={!online}
      title="Previous track"
      aria-label="Previous track"
    >
      <svg width="18" height="18" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
        <path d="M6 6h2v12H6zm3.5 6l8.5 6V6z" />
      </svg>
    </button>

    <button
      type="button"
      class="play-btn"
      onclick={() => onAction('play_pause')}
      disabled={!online}
      title={isPlaying ? 'Pause (Space)' : 'Play (Space)'}
      aria-label={isPlaying ? 'Pause' : 'Play'}
    >
      {#if isPlaying}
        <svg width="20" height="20" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
          <path d="M6 5h4v14H6zm8 0h4v14h-4z" />
        </svg>
      {:else}
        <svg width="20" height="20" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
          <path d="M8 5v14l11-7z" />
        </svg>
      {/if}
    </button>

    <button
      type="button"
      class="transport-btn"
      onclick={() => onAction('next')}
      disabled={!online}
      title="Next track"
      aria-label="Next track"
    >
      <svg width="18" height="18" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
        <path d="M16 6h2v12h-2zm-10 0l8.5 6L6 18z" />
      </svg>
    </button>
  </div>

  <div class="volume-row">
    <button
      type="button"
      class="mute-btn"
      class:muted={isMuted}
      onclick={() => onAction('volume_mute')}
      disabled={!online}
      title={isMuted ? 'Unmute (M)' : 'Mute (M)'}
      aria-label={isMuted ? 'Unmute' : 'Mute'}
    >
      {#if isMuted || currentVolumePct === 0}
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M11 5L6 9H2v6h4l5 4V5z" />
          <path d="M23 9l-6 6M17 9l6 6" />
        </svg>
      {:else}
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M11 5L6 9H2v6h4l5 4V5z" />
          <path d="M15.54 8.46a5 5 0 0 1 0 7.07" />
          <path d="M19.07 4.93a10 10 0 0 1 0 14.14" />
        </svg>
      {/if}
    </button>

    <input
      type="range"
      min="0"
      max="100"
      step="1"
      value={currentVolumePct}
      disabled={!online}
      class="volume-slider"
      aria-label={`${targetLabel} volume`}
      oninput={handleSliderInput}
      onchange={handleSliderCommit}
    />

    <span class="vol-pct">{isMuted ? 'Muted' : `${currentVolumePct}%`}</span>
  </div>

  {#if onHandoff && media?.status !== 'stopped' && media?.title?.trim() && media?.url && /^https?:\/\//i.test(media.url)}
    <div class="handoff-row">
      {#if target === 'pc'}
        <button type="button" class="handoff-pill" onclick={() => onHandoff('phone')}>
          Continue on Phone
        </button>
        <button type="button" class="handoff-pill" onclick={() => onHandoff('tv')}>
          Continue on TV
        </button>
      {:else if target === 'tv'}
        <button type="button" class="handoff-pill" onclick={() => onHandoff('pc')}>
          Continue on PC
        </button>
      {/if}
    </div>
  {/if}
</section>

<style>
  .media-card {
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding: 16px;
    border-radius: 20px;
    background: var(--m3-surface);
    border: 1px solid var(--m3-card-border);
    flex-shrink: 0;
  }

  .media-header {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
  }

  .media-meta {
    min-width: 0;
    flex: 1;
  }

  .media-eyebrow {
    font-size: 10px;
    font-weight: 800;
    text-transform: uppercase;
    letter-spacing: 0.08em;
    color: var(--m3-primary);
    margin-bottom: 3px;
  }

  .handoff-row {
    display: flex;
    gap: 6px;
  }

  .handoff-pill {
    flex: 1;
    border: none;
    height: 26px;
    border-radius: 999px;
    background: var(--m3-surface-low, rgba(128, 128, 128, 0.1));
    color: var(--m3-ink);
    font-size: 10.5px;
    font-weight: 700;
    cursor: pointer;
    transition: opacity var(--motion-fast) var(--ease-out);
  }

  .handoff-pill:hover {
    opacity: 0.85;
  }

  .media-title {
    font-size: 15px;
    font-weight: 800;
    letter-spacing: -0.015em;
    color: var(--m3-ink);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .media-sub {
    font-size: 12px;
    font-weight: 500;
    color: var(--m3-ink-muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    margin-top: 2px;
  }

  /* Equalizer animated strictly with transform: scaleY */
  .eq {
    display: flex;
    align-items: flex-end;
    gap: 3px;
    height: 18px;
    padding-top: 2px;
    flex-shrink: 0;
  }

  .eq-bar {
    width: 3px;
    height: 16px;
    border-radius: 999px;
    background: var(--m3-primary);
    transform-origin: bottom center;
    transform: scaleY(0.28);
    opacity: 0.35;
    transition: opacity var(--motion-fast) var(--ease-out);
  }

  .eq.active .eq-bar {
    opacity: 1;
  }

  .eq.active .b1 {
    animation: eq-bounce 760ms var(--ease-out) infinite;
  }

  .eq.active .b2 {
    animation: eq-bounce 640ms var(--ease-out) 140ms infinite;
  }

  .eq.active .b3 {
    animation: eq-bounce 840ms var(--ease-out) 260ms infinite;
  }

  @keyframes eq-bounce {
    0%, 100% {
      transform: scaleY(0.28);
    }
    50% {
      transform: scaleY(1);
    }
  }

  .transport-row {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 14px;
  }

  .transport-btn {
    width: 40px;
    height: 40px;
    border: none;
    border-radius: 12px;
    background: var(--md-sys-color-surface-container);
    color: var(--m3-ink);
    display: grid;
    place-items: center;
    cursor: pointer;
  }

  .transport-btn:hover:not(:disabled) {
    background: var(--md-sys-color-surface-container-high);
  }

  .play-btn {
    width: 52px;
    height: 44px;
    border: none;
    border-radius: 16px;
    background: var(--m3-primary);
    color: var(--md-sys-color-on-primary);
    display: grid;
    place-items: center;
    cursor: pointer;
  }

  .play-btn:hover:not(:disabled) {
    opacity: 0.92;
  }

  .transport-btn:disabled,
  .play-btn:disabled,
  .mute-btn:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .volume-row {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .mute-btn {
    width: 30px;
    height: 30px;
    border: none;
    border-radius: 9px;
    background: transparent;
    color: var(--m3-ink-muted);
    display: grid;
    place-items: center;
    cursor: pointer;
    flex-shrink: 0;
  }

  .mute-btn:hover:not(:disabled) {
    background: var(--md-sys-color-surface-container);
    color: var(--m3-ink);
  }

  .mute-btn.muted {
    background: var(--m3-coral-container);
    color: var(--m3-on-coral-container);
  }

  .volume-slider {
    flex: 1;
    min-width: 0;
    accent-color: var(--m3-primary);
    height: 4px;
    cursor: pointer;
  }

  .vol-pct {
    font-size: 11px;
    font-weight: 700;
    font-variant-numeric: tabular-nums;
    color: var(--m3-ink-muted);
    min-width: 42px;
    text-align: right;
    white-space: nowrap;
    flex-shrink: 0;
  }

  .seek-wrap {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .seek-slider {
    width: 100%;
    accent-color: var(--m3-primary);
    height: 4px;
    margin: 0;
    cursor: pointer;
  }

  .seek-times {
    display: flex;
    justify-content: space-between;
    font-size: 10px;
    font-weight: 700;
    font-variant-numeric: tabular-nums;
    color: var(--m3-ink-muted);
  }
</style>
