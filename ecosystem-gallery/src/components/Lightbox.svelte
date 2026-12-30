<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import {
    formatBytes,
    formatDuration,
    formatLightboxDate,
    fullImageUrl,
    isHeavyVideo,
    isPixelPath,
    mediaUrl,
    thumbUrl,
    type CropPreset,
    type EditEstimate,
    type EditParams,
    type EditSaveResult,
    type GalleryConfig,
    type MediaItem,
  } from '../lib/types';

  let {
    items,
    index,
    config,
    onClose,
    onChangeIndex,
    onToggleFavorite,
    onCopy,
    onCopyUri,
    onCast,
    onTrash,
    onOpenExternal,
    onProbeVideo,
    onSaveToPc,
    onNotify,
    onImageEdited,
  }: {
    items: MediaItem[];
    index: number;
    config: GalleryConfig;
    onClose: () => void;
    onChangeIndex: (idx: number) => void;
    onToggleFavorite: (path: string) => void;
    onCopy: (item: MediaItem) => void;
    onCopyUri: (item: MediaItem) => void;
    onCast: (path: string) => void;
    onTrash: (path: string) => void;
    onOpenExternal: (path: string) => void;
    onProbeVideo: (path: string) => void;
    onSaveToPc?: (path: string) => void;
    onNotify?: (msg: string) => void;
    onImageEdited?: (savedPath: string) => void;
  } = $props();

  let zoom = $state(1);
  let tx = $state(0);
  let ty = $state(0);
  let dragging = $state(false);
  let dragStartX = 0;
  let dragStartY = 0;
  let rotation = $state(0);
  let showInfo = $state(false);
  let playing = $state(false);

  // Quick Edit & Privacy state
  let showEdit = $state(false);
  let cropPreset = $state<CropPreset>('free');
  let cropInsetX = $state(0);
  let cropInsetY = $state(0);
  let editRotate = $state(0);
  let flipH = $state(false);
  let flipV = $state(false);
  let stripExif = $state(true);
  let editEstimate = $state<EditEstimate | null>(null);
  let editBusy = $state(false);

  // Video state
  let videoEl = $state<HTMLVideoElement | null>(null);
  let videoPaused = $state(true);
  let videoMuted = $state(false);
  let videoLoop = $state(false);
  let videoVolume = $state(1);
  let currentTime = $state(0);
  let duration = $state(0);
  let videoError = $state<string | null>(null);
  let videoRetryKey = $state(0);
  let forceInlineHeavy = $state(false);
  let probeWaitDone = $state(false);
  let autoLaunchedPath: string | null = null;

  let item = $derived(items[index]);
  let isVideo = $derived(item?.kind === 'video');
  let isPixel = $derived(!!item && isPixelPath(item.path));
  let heavyVideo = $derived(!!item && isHeavyVideo(item));
  let awaitingHeavyProbe = $derived(
    isVideo &&
      config.auto_open_heavy_videos_in_mpv &&
      !forceInlineHeavy &&
      !heavyVideo &&
      !probeWaitDone &&
      !item?.video_codec &&
      (item?.width ?? 0) === 0,
  );
  let useExternalHeavyView = $derived(
    isVideo && config.auto_open_heavy_videos_in_mpv && !forceInlineHeavy && heavyVideo,
  );
  let isRasterEditable = $derived(!!item && item.kind === 'image' && item.ext !== 'svg' && !isPixel);
  let stamp = $derived(item ? formatLightboxDate(item.modified_at) : { date: '', time: '' });
  let playerLabel = $derived(
    config.preferred_video_player === 'vlc'
      ? 'VLC'
      : config.preferred_video_player === 'system'
        ? 'System'
        : 'mpv',
  );
  let filmStart = $derived(Math.max(0, index - 9));
  let filmEnd = $derived(Math.min(items.length, index + 10));
  let filmItems = $derived(
    items.slice(filmStart, filmEnd).map((f, offset) => ({ item: f, realIdx: filmStart + offset })),
  );

  // Cleanly reset zoom, pan, rotation, and video playback state whenever active item changes
  $effect(() => {
    void item?.path;
    zoom = 1;
    tx = 0;
    ty = 0;
    dragging = false;
    rotation = 0;
    showEdit = false;
    resetEditState();
    videoError = null;
    forceInlineHeavy = false;
    probeWaitDone = false;
    autoLaunchedPath = null;
    currentTime = 0;
    duration = item?.duration_secs ?? 0;
    videoMuted = config.video_mute_default;
    videoLoop = config.video_loop;
    videoPaused = !config.video_autoplay;
    if (item && item.kind === 'video') {
      playing = false;
      if (item.duration_secs === null || !item.video_codec) {
        onProbeVideo(item.path);
      }
    }
  });

  // Allow up to 800ms for ffprobe metadata so heavy videos open directly in mpv without stalling WebKitGTK
  $effect(() => {
    if (!awaitingHeavyProbe) return;
    const t = setTimeout(() => {
      probeWaitDone = true;
    }, 800);
    return () => clearTimeout(t);
  });

  // Automatically hand off heavy videos (AV1 / HEVC / >1080p) to the external player once per view
  $effect(() => {
    if (!useExternalHeavyView || !item) return;
    if (autoLaunchedPath === item.path) return;
    autoLaunchedPath = item.path;
    onOpenExternal(item.path);
  });

  $effect(() => {
    if (!playing || isVideo) return;
    const t = setInterval(() => {
      if (index < items.length - 1) onChangeIndex(index + 1);
      else playing = false;
    }, 3000);
    return () => clearInterval(t);
  });

  function toggleZoom() {
    if (zoom > 1) {
      zoom = 1;
      tx = 0;
      ty = 0;
    } else {
      zoom = 2;
      tx = 0;
      ty = 0;
    }
  }

  function onPointerDown(e: PointerEvent) {
    if (zoom <= 1 || isVideo || e.button !== 0) return;
    dragging = true;
    dragStartX = e.clientX - tx;
    dragStartY = e.clientY - ty;
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
  }

  function onPointerMove(e: PointerEvent) {
    if (!dragging) return;
    tx = e.clientX - dragStartX;
    ty = e.clientY - dragStartY;
  }

  function onPointerUp() {
    dragging = false;
  }

  function togglePlay() {
    if (!videoEl || videoError) return;
    if (videoEl.paused) {
      videoEl.play().catch(() => {});
    } else {
      videoEl.pause();
    }
  }

  function seekBy(deltaSecs: number) {
    if (!videoEl) return;
    const max = Number.isFinite(videoEl.duration) ? videoEl.duration : duration || 0;
    const next = Math.max(0, Math.min(max || Infinity, videoEl.currentTime + deltaSecs));
    videoEl.currentTime = next;
    currentTime = next;
  }

  function onScrub(e: Event) {
    if (!videoEl) return;
    const val = Number((e.currentTarget as HTMLInputElement).value);
    videoEl.currentTime = val;
    currentTime = val;
  }

  function toggleMute() {
    videoMuted = !videoMuted;
    if (videoEl) videoEl.muted = videoMuted;
  }

  function onVolumeInput(e: Event) {
    const val = Number((e.currentTarget as HTMLInputElement).value);
    videoVolume = val;
    videoMuted = val === 0;
    if (videoEl) {
      videoEl.volume = val;
      videoEl.muted = videoMuted;
    }
  }

  function resetEditState() {
    cropPreset = 'free';
    cropInsetX = 0;
    cropInsetY = 0;
    editRotate = 0;
    flipH = false;
    flipV = false;
    stripExif = true;
    editEstimate = null;
  }

  function currentEditParams(): EditParams {
    const ix = Math.max(0, Math.min(40, cropInsetX)) / 100;
    const iy = Math.max(0, Math.min(40, cropInsetY)) / 100;
    return {
      path: item.path,
      crop_preset: cropPreset,
      crop_x: cropPreset === 'free' ? ix : undefined,
      crop_y: cropPreset === 'free' ? iy : undefined,
      crop_w: cropPreset === 'free' ? 1 - ix * 2 : undefined,
      crop_h: cropPreset === 'free' ? 1 - iy * 2 : undefined,
      rotate_deg: editRotate,
      flip_h: flipH,
      flip_v: flipV,
      strip_exif: stripExif,
    };
  }

  let estReqId = 0;
  $effect(() => {
    if (!showEdit || !isRasterEditable || !item) return;
    const params = currentEditParams();
    const myReq = ++estReqId;
    const t = setTimeout(async () => {
      try {
        const est = await invoke<EditEstimate>('estimate_edited_image', { params });
        if (myReq === estReqId) editEstimate = est;
      } catch {}
    }, 140);
    return () => clearTimeout(t);
  });

  async function saveEditedCopy() {
    if (!item || !isRasterEditable) return;
    editBusy = true;
    try {
      const res = await invoke<EditSaveResult>('save_edited_image', {
        params: currentEditParams(),
      });
      const file = res.saved_path.split('/').pop() ?? res.saved_path;
      onNotify?.(`Saved copy: ${file} (${res.width}×${res.height})`);
      onImageEdited?.(res.saved_path);
    } catch (err) {
      onNotify?.(`Edit save failed: ${err}`);
    } finally {
      editBusy = false;
    }
  }

  async function copyEditedPng() {
    if (!item || !isRasterEditable) return;
    editBusy = true;
    try {
      const msg = await invoke<string>('copy_edited_image_to_clipboard', {
        params: currentEditParams(),
      });
      onNotify?.(msg);
    } catch (err) {
      onNotify?.(`Copy edited failed: ${err}`);
    } finally {
      editBusy = false;
    }
  }

  function handleKeydown(e: KeyboardEvent) {
    const tag = (e.target as HTMLElement | null)?.tagName ?? '';
    if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return;
    if (!item) return;

    if ((e.key === 'o' || e.key === 'O') && !e.ctrlKey && !e.metaKey) {
      e.preventDefault();
      onOpenExternal(item.path);
      return;
    }
    if ((e.key === 'e' || e.key === 'E') && !e.ctrlKey && !e.metaKey && isRasterEditable) {
      e.preventDefault();
      showEdit = !showEdit;
      return;
    }
    if ((e.key === 'i' || e.key === 'I') && !e.ctrlKey && !e.metaKey) {
      e.preventDefault();
      showInfo = !showInfo;
      return;
    }
    if (item.kind === 'video') {
      if (useExternalHeavyView && (e.code === 'Space' || e.key === 'Enter') && !e.ctrlKey && !e.metaKey) {
        e.preventDefault();
        onOpenExternal(item.path);
        return;
      }
      if (e.code === 'Space' && !e.ctrlKey && !e.metaKey) {
        e.preventDefault();
        togglePlay();
      } else if (e.key === 'ArrowLeft' && !e.altKey) {
        e.preventDefault();
        seekBy(e.shiftKey ? -15 : -5);
      } else if (e.key === 'ArrowRight' && !e.altKey) {
        e.preventDefault();
        seekBy(e.shiftKey ? 15 : 5);
      } else if ((e.key === 'm' || e.key === 'M') && !e.ctrlKey && !e.metaKey) {
        e.preventDefault();
        toggleMute();
      } else if (e.key === '[' || e.key === 'PageUp') {
        e.preventDefault();
        if (index > 0) onChangeIndex(index - 1);
      } else if (e.key === ']' || e.key === 'PageDown') {
        e.preventDefault();
        if (index < items.length - 1) onChangeIndex(index + 1);
      }
    }
  }

  onMount(() => {
    window.addEventListener('keydown', handleKeydown);
    return () => window.removeEventListener('keydown', handleKeydown);
  });
</script>

{#if item}
  <div class={isVideo ? 'overlay video-mode' : 'overlay'} role="dialog" aria-modal="true" aria-label={item.name}>
    <header class="topbar">
      <button class="circle-btn" onclick={onClose} title="Back (Esc)" aria-label="Close">
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round">
          <polyline points="15 18 9 12 15 6" />
        </svg>
      </button>

      <div class="center-stamp">
        <div class="date">{stamp.date}</div>
        <div class="time">{stamp.time || item.name}</div>
      </div>

      <div class="action-pill">
        {#if isVideo}
          <button
            class="tb-btn"
            onclick={togglePlay}
            title="Play / Pause (Space)"
            aria-label="Play or Pause"
          >
            {#if videoPaused}
              <svg width="15" height="15" viewBox="0 0 24 24" fill="currentColor"><polygon points="6 4 20 12 6 20 6 4" /></svg>
            {:else}
              <svg width="15" height="15" viewBox="0 0 24 24" fill="currentColor"><rect x="6" y="4" width="4" height="16" rx="1" /><rect x="14" y="4" width="4" height="16" rx="1" /></svg>
            {/if}
          </button>
          <button
            class="pill-btn primary open-ext-btn"
            onclick={() => onOpenExternal(item.path)}
            title="Open in {playerLabel} (O)"
          >
            {playerLabel}
          </button>
        {:else}
          <button class={playing ? 'tb-btn active' : 'tb-btn'} onclick={() => (playing = !playing)} title="Slideshow">
            {#if playing}
              <svg width="15" height="15" viewBox="0 0 24 24" fill="currentColor"><rect x="6" y="4" width="4" height="16" rx="1" /><rect x="14" y="4" width="4" height="16" rx="1" /></svg>
            {:else}
              <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round"><polygon points="6 4 20 12 6 20 6 4" /></svg>
            {/if}
          </button>
          <button class="tb-btn" onclick={() => (rotation = (rotation - 90) % 360)} title="Rotate left">
            <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M3 12a9 9 0 1 0 3-6.7L3 8" /><path d="M3 3v5h5" /></svg>
          </button>
          <button class="tb-btn" onclick={() => (rotation = (rotation + 90) % 360)} title="Rotate right">
            <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M21 12a9 9 0 1 1-3-6.7L21 8" /><path d="M21 3v5h-5" /></svg>
          </button>
          {#if isRasterEditable}
            <button
              class={showEdit ? 'tb-btn active' : 'tb-btn'}
              onclick={() => (showEdit = !showEdit)}
              title="Quick Edit & Strip EXIF (E)"
              aria-label="Edit"
            >
              <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 20h9" /><path d="M16.5 3.5a2.12 2.12 0 1 1 3 3L7 19l-4 1 1-4Z" /></svg>
            </button>
          {/if}
        {/if}

        <button class={item.is_favorite ? 'tb-btn fav' : 'tb-btn'} onclick={() => onToggleFavorite(item.path)} title="Favorite (F)">
          <svg width="15" height="15" viewBox="0 0 24 24" fill={item.is_favorite ? 'currentColor' : 'none'} stroke="currentColor" stroke-width="2">
            <path d="M20.84 4.61a5.5 5.5 0 0 0-7.78 0L12 5.67l-1.06-1.06a5.5 5.5 0 0 0-7.78 7.78L12 21.23l8.84-8.84a5.5 5.5 0 0 0 0-7.78z" />
          </svg>
        </button>
        <button class="tb-btn" onclick={() => onCopy(item)} title="Copy (Ctrl+C)">
          <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect x="9" y="9" width="11" height="11" rx="2" /><path d="M5 15V5a2 2 0 0 1 2-2h10" /></svg>
        </button>
        <button class="tb-btn" onclick={() => onCopyUri(item)} title="Copy file URI (Ctrl+Shift+C)">
          <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z" /><polyline points="14 2 14 8 20 8" /></svg>
        </button>
        <button class={showInfo ? 'tb-btn active' : 'tb-btn'} onclick={() => (showInfo = !showInfo)} title="Info (I)">
          <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="12" cy="12" r="9" /><line x1="12" y1="10" x2="12" y2="16" /><circle cx="12" cy="7" r="0.6" fill="currentColor" /></svg>
        </button>
        <button class="tb-btn" onclick={() => onCast(item.path)} title="Cast to Android TV (C)">
          <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M2 8V6a2 2 0 0 1 2-2h16a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2h-6" /><path d="M2 20h.01M2 16a4 4 0 0 1 4 4M2 12a8 8 0 0 1 8 8" /></svg>
        </button>
        {#if isPixel && onSaveToPc}
          <button class="pill-btn primary open-ext-btn" onclick={() => onSaveToPc(item.path)} title="Save copy to Pictures/Ecosystem/Pixel">
            Save to PC
          </button>
        {:else}
          <button class="tb-btn danger" onclick={() => onTrash(item.path)} title="Move to Trash (Del)">
            <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><polyline points="3 6 5 6 21 6" /><path d="M19 6l-1 14H6L5 6m5 0V4h4v2" /></svg>
          </button>
        {/if}
      </div>
    </header>

    <main class="stage">
      {#if index > 0}
        <button class="stage-nav prev" onclick={() => onChangeIndex(index - 1)} title="Previous" aria-label="Previous">‹</button>
      {/if}

      {#if isVideo}
        <div class="video-stage">
          {#if videoError}
            <div class="video-error-card">
              <svg width="36" height="36" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8">
                <circle cx="12" cy="12" r="10" />
                <line x1="12" y1="8" x2="12" y2="12" />
                <circle cx="12" cy="16" r="0.6" fill="currentColor" />
              </svg>
              <h4>WebKitGTK could not decode this video</h4>
              <p class="err-file">{item.name}</p>
              <p class="err-detail">
                {#if item.video_codec}
                  Codec: <strong>{item.video_codec.toUpperCase()}</strong> ·
                {/if}
                {videoError}
              </p>
              <div class="err-actions">
                <button class="pill-btn primary" onclick={() => onOpenExternal(item.path)}>
                  Open in {playerLabel} (O)
                </button>
                <button
                  class="pill-btn"
                  onclick={() => {
                    videoError = null;
                    videoRetryKey += 1;
                  }}
                >
                  Retry
                </button>
              </div>
            </div>
          {:else if useExternalHeavyView}
            <div class="video-viewport">
              <img
                class="heavy-poster"
                src={thumbUrl(item.path, 'large')}
                alt={item.name}
                draggable="false"
                onclick={() => onOpenExternal(item.path)}
              />
            </div>

            <div class="heavy-bar">
              <div class="heavy-meta">
                <span class="heavy-badge">
                  {[
                    item.video_codec ? item.video_codec.toUpperCase() : 'VIDEO',
                    item.width > 0 && item.height > 0 ? `${item.width}×${item.height}` : '',
                    formatDuration(item.duration_secs ?? duration),
                  ]
                    .filter(Boolean)
                    .join(' · ')}
                </span>
                <span class="heavy-hint">Opened smoothly in {playerLabel} (0 drops)</span>
              </div>
              <div class="heavy-actions">
                <button class="pill-btn primary" onclick={() => onOpenExternal(item.path)}>
                  Play in {playerLabel} (O)
                </button>
                <button class="pill-btn heavy-inline-btn" onclick={() => (forceInlineHeavy = true)}>
                  Play inline anyway
                </button>
              </div>
            </div>
          {:else if awaitingHeavyProbe}
            <div class="video-viewport">
              <img
                class="heavy-poster"
                src={thumbUrl(item.path, 'large')}
                alt={item.name}
                draggable="false"
              />
            </div>
          {:else}
            <div class="video-viewport">
              {#key `${item.path}:${videoRetryKey}`}
                <video
                  bind:this={videoEl}
                  class="video-el"
                  src={mediaUrl(item.path)}
                  poster={thumbUrl(item.path, 'large')}
                  preload="metadata"
                  autoplay={config.video_autoplay}
                  muted={videoMuted}
                  loop={videoLoop}
                  playsinline
                  onclick={togglePlay}
                  ondblclick={() => onOpenExternal(item.path)}
                  onplay={() => (videoPaused = false)}
                  onpause={() => (videoPaused = true)}
                  onloadedmetadata={() => {
                    if (videoEl && Number.isFinite(videoEl.duration)) {
                      duration = videoEl.duration;
                    }
                  }}
                  ontimeupdate={() => {
                    if (videoEl) currentTime = videoEl.currentTime;
                  }}
                  onerror={() => {
                    const code = videoEl?.error?.code;
                    videoError =
                      code === 4
                        ? 'Format/codec unsupported by GStreamer in WebKitGTK (common with HEVC/AV1/4K on nouveau).'
                        : 'Playback error occurred while streaming video.';
                  }}
                >
                  <track kind="captions" />
                </video>
              {/key}
            </div>

            <div class="video-controls">
              <button class="vc-btn" onclick={togglePlay} title="Play / Pause (Space)">
                {#if videoPaused}
                  <svg width="15" height="15" viewBox="0 0 24 24" fill="currentColor"><polygon points="6 4 20 12 6 20 6 4" /></svg>
                {:else}
                  <svg width="15" height="15" viewBox="0 0 24 24" fill="currentColor"><rect x="6" y="4" width="4" height="16" rx="1" /><rect x="14" y="4" width="4" height="16" rx="1" /></svg>
                {/if}
              </button>

              <span class="vc-time">{formatDuration(currentTime) || '0:00'}</span>
              <input
                class="vc-scrub"
                type="range"
                min="0"
                max={duration > 0 ? duration : 1}
                step="0.1"
                value={currentTime}
                oninput={onScrub}
                aria-label="Seek video"
              />
              <span class="vc-time">{formatDuration(duration) || '—'}</span>

              <button class="vc-btn" onclick={toggleMute} title="Mute / Unmute (M)">
                {#if videoMuted}
                  <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5" /><line x1="23" y1="9" x2="17" y2="15" /><line x1="17" y1="9" x2="23" y2="15" /></svg>
                {:else}
                  <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5" /><path d="M15.54 8.46a5 5 0 0 1 0 7.07" /></svg>
                {/if}
              </button>
              <input
                class="vc-vol"
                type="range"
                min="0"
                max="1"
                step="0.05"
                value={videoMuted ? 0 : videoVolume}
                oninput={onVolumeInput}
                aria-label="Volume"
              />

              <button
                class={videoLoop ? 'vc-btn active' : 'vc-btn'}
                onclick={() => {
                  videoLoop = !videoLoop;
                  if (videoEl) videoEl.loop = videoLoop;
                }}
                title="Loop"
              >
                <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><polyline points="17 1 21 5 17 9" /><path d="M3 11V9a4 4 0 0 1 4-4h14" /><polyline points="7 23 3 19 7 15" /><path d="M21 13v2a4 4 0 0 1-4 4H3" /></svg>
              </button>
            </div>
          {/if}
        </div>
      {:else}
        <div
          class={zoom > 1 ? (dragging ? 'img-box grabbing' : 'img-box zoomable') : 'img-box'}
          role="presentation"
          onpointerdown={onPointerDown}
          onpointermove={onPointerMove}
          onpointerup={onPointerUp}
          onpointercancel={onPointerUp}
        >
          {#key item.path}
            <img
              class="stage-img"
              src={fullImageUrl(item.path)}
              alt={item.name}
              draggable="false"
              style={`transform: translate(${tx}px, ${ty}px) scale(${zoom}) rotate(${showEdit ? editRotate : rotation}deg) scaleX(${showEdit && flipH ? -1 : 1}) scaleY(${showEdit && flipV ? -1 : 1});`}
              ondblclick={toggleZoom}
            />
          {/key}
        </div>
      {/if}

      {#if showEdit && isRasterEditable}
        <aside class="edit-panel" aria-label="Quick Edit & Privacy">
          <div class="ep-head">
            <strong>Quick Edit &amp; Privacy</strong>
            <button class="ep-reset" onclick={resetEditState}>Reset</button>
          </div>

          <div class="ep-label">CROP PRESET</div>
          <div class="seg-pill" style="width:100%; justify-content:space-between;">
            {#each ['free', '1:1', '16:9', '9:16'] as const as preset}
              <button
                class={cropPreset === preset ? 'seg-item active' : 'seg-item'}
                style="flex:1;"
                onclick={() => (cropPreset = preset)}
              >{preset === 'free' ? 'Free' : preset}</button>
            {/each}
          </div>

          {#if cropPreset === 'free'}
            <label class="ep-slider">
              <span>Trim X ({cropInsetX * 2}%)</span>
              <input type="range" min="0" max="35" step="1" bind:value={cropInsetX} />
            </label>
            <label class="ep-slider">
              <span>Trim Y ({cropInsetY * 2}%)</span>
              <input type="range" min="0" max="35" step="1" bind:value={cropInsetY} />
            </label>
          {/if}

          <div class="ep-label">TRANSFORM</div>
          <div class="ep-row">
            <button class="pill-btn" onclick={() => (editRotate = (editRotate + 270) % 360)}>↺ 90°</button>
            <button class="pill-btn" onclick={() => (editRotate = (editRotate + 90) % 360)}>↻ 90°</button>
            <button class={flipH ? 'pill-btn primary' : 'pill-btn'} onclick={() => (flipH = !flipH)}>Flip H</button>
            <button class={flipV ? 'pill-btn primary' : 'pill-btn'} onclick={() => (flipV = !flipV)}>Flip V</button>
          </div>

          <div class="ep-switch">
            <div>
              <strong>Strip EXIF (Privacy)</strong>
              <span>Removes GPS &amp; camera metadata</span>
            </div>
            <label class="toggle-switch">
              <input type="checkbox" bind:checked={stripExif} />
              <span class="toggle-track"></span>
            </label>
          </div>

          {#if editEstimate}
            <div class="ep-estimate">
              <span>{editEstimate.orig_width}×{editEstimate.orig_height} ({formatBytes(editEstimate.orig_bytes)})</span>
              <strong>→ {editEstimate.new_width}×{editEstimate.new_height} (~{formatBytes(editEstimate.est_bytes)})</strong>
            </div>
          {/if}

          <div class="ep-actions">
            <button class="pill-btn" disabled={editBusy} onclick={copyEditedPng}>
              Copy Edited PNG
            </button>
            <button class="pill-btn primary" disabled={editBusy} onclick={saveEditedCopy}>
              {editBusy ? 'Saving…' : 'Save Copy'}
            </button>
          </div>
        </aside>
      {/if}

      {#if index < items.length - 1}
        <button class="stage-nav next" onclick={() => onChangeIndex(index + 1)} title="Next" aria-label="Next">›</button>
      {/if}

      {#if showInfo}
        <aside class="info-card">
          <h4>{item.name}</h4>
          <div class="kv"><span>Type</span><strong>{item.kind === 'video' ? 'Video' : 'Image'} ({item.ext.toUpperCase()})</strong></div>
          <div class="kv"><span>Size</span><strong>{formatBytes(item.size_bytes)}</strong></div>
          <div class="kv"><span>Resolution</span><strong>{item.width > 0 ? `${item.width} × ${item.height}` : '—'}</strong></div>
          {#if isVideo}
            <div class="kv"><span>Duration</span><strong>{formatDuration(item.duration_secs ?? duration) || '—'}</strong></div>
            <div class="kv"><span>Codec</span><strong>{item.video_codec ? item.video_codec.toUpperCase() : '—'}</strong></div>
          {/if}
          <div class="kv"><span>Folder</span><strong class="path">{item.folder}</strong></div>
        </aside>
      {/if}
    </main>

    <footer class="filmstrip">
      {#each filmItems as entry (entry.item.path)}
        <button
          class={entry.realIdx === index ? 'film current' : 'film'}
          onclick={() => onChangeIndex(entry.realIdx)}
          title={entry.item.name}
        >
          <img src={thumbUrl(entry.item.path, 'normal')} alt="" loading="lazy" decoding="async" />
          {#if entry.item.kind === 'video'}
            <span class="film-play">▶</span>
          {/if}
        </button>
      {/each}
    </footer>
  </div>
{/if}

<style>
  .overlay {
    position: fixed;
    inset: 0;
    z-index: 100;
    background: var(--bg);
    color: var(--text);
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .overlay.video-mode {
    background: #000000;
    color: #f5f5f8;
  }

  .topbar {
    display: grid;
    grid-template-columns: 1fr auto 1fr;
    align-items: center;
    padding: 10px 16px;
    gap: 12px;
    border-bottom: 1px solid var(--border);
    flex: none;
  }

  .overlay.video-mode .topbar {
    border-bottom-color: #1f1f26;
  }

  .overlay.video-mode .circle-btn,
  .overlay.video-mode .action-pill {
    background: #141418;
    border-color: #2a2a33;
    color: #f5f5f8;
  }

  .overlay.video-mode .tb-btn {
    color: #f5f5f8;
  }

  .overlay.video-mode .tb-btn:hover {
    background: #22222b;
  }

  .center-stamp {
    text-align: center;
    min-width: 0;
  }

  .date {
    font-size: 13px;
    font-weight: 800;
  }

  .time {
    font-size: 11px;
    color: var(--text-muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .overlay.video-mode .time {
    color: #9ca3af;
  }

  .action-pill {
    justify-self: end;
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 4px 6px;
    border-radius: 999px;
    border: 1px solid var(--border);
    background: var(--surface);
  }

  .open-ext-btn {
    padding: 4px 10px;
    font-size: 12px;
    margin: 0 3px;
  }

  .tb-btn {
    width: 30px;
    height: 30px;
    border: 0;
    border-radius: 999px;
    background: transparent;
    color: var(--text);
    display: grid;
    place-items: center;
  }

  .tb-btn:hover {
    background: var(--surface-2);
  }

  .tb-btn.active {
    background: var(--accent-soft);
    color: var(--accent);
  }

  .tb-btn.fav {
    color: #e11d48;
  }

  .tb-btn.danger:hover {
    color: var(--remove-ink);
  }

  .stage {
    position: relative;
    flex: 1;
    min-height: 0;
    min-width: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    overflow: hidden;
    padding: 12px 58px;
  }

  .stage-nav {
    position: absolute;
    top: 50%;
    transform: translateY(-50%);
    z-index: 4;
    width: 36px;
    height: 54px;
    border-radius: 12px;
    border: 1px solid var(--border);
    background: var(--surface);
    color: var(--text);
    font-size: 24px;
    display: grid;
    place-items: center;
    opacity: 0.85;
  }

  .overlay.video-mode .stage-nav {
    background: #141418;
    border-color: #2a2a33;
    color: #f5f5f8;
  }

  .stage-nav:hover {
    opacity: 1;
    background: var(--surface-2);
  }

  .stage-nav.prev {
    left: 12px;
  }

  .stage-nav.next {
    right: 12px;
  }

  .img-box {
    flex: 1;
    width: 100%;
    height: 100%;
    min-height: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    overflow: hidden;
    position: relative;
  }

  .img-box.zoomable {
    cursor: grab;
  }

  .img-box.grabbing {
    cursor: grabbing;
  }

  .stage-img {
    display: block;
    max-width: 100%;
    max-height: 100%;
    width: auto;
    height: auto;
    object-fit: contain;
    user-select: none;
    -webkit-user-drag: none;
    border-radius: 4px;
    cursor: zoom-in;
  }

  .img-box.zoomable .stage-img {
    cursor: grab;
  }

  .img-box.grabbing .stage-img {
    cursor: grabbing;
  }

  .video-stage {
    flex: 1;
    width: 100%;
    height: 100%;
    min-height: 0;
    min-width: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 10px;
  }

  .video-viewport {
    flex: 1;
    width: 100%;
    min-height: 0;
    background: #000000;
    display: flex;
    align-items: center;
    justify-content: center;
    overflow: hidden;
    border-radius: 8px;
    position: relative;
  }

  .video-el {
    display: block;
    max-width: 100%;
    max-height: 100%;
    width: auto;
    height: auto;
    object-fit: contain;
    transform: none;
    position: relative;
    z-index: 1;
    background: #000000;
    outline: none;
  }

  .video-controls {
    width: min(820px, 100%);
    flex: none;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 7px 14px;
    border-radius: 999px;
    border: 1px solid #2a2a33;
    background: #141418;
    color: #f5f5f8;
  }

  .vc-btn {
    width: 30px;
    height: 30px;
    border-radius: 999px;
    border: 0;
    background: transparent;
    color: #f5f5f8;
    display: grid;
    place-items: center;
    flex: none;
  }

  .vc-btn:hover {
    background: #22222b;
  }

  .vc-btn.active {
    background: var(--accent-soft);
    color: var(--accent);
  }

  .vc-time {
    font-size: 12px;
    font-weight: 600;
    color: #b4b9c4;
    font-variant-numeric: tabular-nums;
    min-width: 38px;
    text-align: center;
  }

  .vc-scrub {
    flex: 1;
    min-width: 100px;
    accent-color: var(--accent);
  }

  .vc-vol {
    width: 68px;
    accent-color: var(--accent);
  }

  .video-error-card {
    max-width: 440px;
    padding: 28px 24px;
    border-radius: 16px;
    border: 1px solid #2a2a33;
    background: #141418;
    color: #f5f5f8;
    text-align: center;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
  }

  .video-error-card h4 {
    margin: 4px 0 0;
    font-size: 16px;
  }

  .err-file {
    margin: 0;
    font-size: 13px;
    font-weight: 700;
    word-break: break-all;
  }

  .err-detail {
    margin: 0 0 6px;
    font-size: 12px;
    color: #a0a6b3;
    line-height: 1.45;
  }

  .err-actions {
    display: flex;
    gap: 8px;
    margin-top: 6px;
  }

  .heavy-poster {
    display: block;
    max-width: 100%;
    max-height: 100%;
    width: auto;
    height: auto;
    object-fit: contain;
    cursor: pointer;
    border-radius: 6px;
  }

  .heavy-bar {
    width: min(820px, 100%);
    flex: none;
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 10px;
    padding: 9px 14px;
    border-radius: 999px;
    border: 1px solid #2a2a33;
    background: #141418;
    color: #f5f5f8;
  }

  .heavy-meta {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
  }

  .heavy-badge {
    font-size: 11px;
    font-weight: 800;
    padding: 3px 9px;
    border-radius: 999px;
    background: #23232c;
    color: #f5f5f8;
    letter-spacing: 0.02em;
    font-variant-numeric: tabular-nums;
  }

  .heavy-hint {
    font-size: 12px;
    color: #a0a6b3;
    white-space: nowrap;
  }

  .heavy-actions {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .heavy-inline-btn {
    background: #23232c;
    border-color: #32323e;
    color: #e5e7eb;
  }

  .heavy-inline-btn:hover {
    background: #2e2e3a;
  }

  .info-card {
    position: absolute;
    top: 14px;
    right: 60px;
    width: 268px;
    padding: 14px;
    border-radius: 14px;
    background: var(--surface);
    color: var(--text);
    border: 1px solid var(--border);
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.24);
    z-index: 6;
  }

  .info-card h4 {
    margin: 0 0 10px;
    font-size: 13px;
    word-break: break-word;
  }

  .kv {
    display: flex;
    justify-content: space-between;
    gap: 10px;
    font-size: 12px;
    padding: 4px 0;
    border-bottom: 1px solid var(--border);
  }

  .kv span {
    color: var(--text-muted);
  }

  .kv .path {
    text-align: right;
    word-break: break-all;
    max-width: 155px;
  }

  .filmstrip {
    display: flex;
    gap: 6px;
    justify-content: center;
    padding: 8px 16px 12px;
    overflow-x: auto;
    border-top: 1px solid var(--border);
    flex: none;
  }

  .overlay.video-mode .filmstrip {
    border-top-color: #1f1f26;
  }

  .film {
    position: relative;
    width: 46px;
    height: 46px;
    padding: 0;
    border-radius: 8px;
    border: 2px solid transparent;
    background: var(--surface-2);
    overflow: hidden;
    flex: none;
  }

  .overlay.video-mode .film {
    background: #1a1a22;
  }

  .film.current {
    border-color: var(--accent);
    box-shadow: 0 0 0 1px var(--accent);
  }

  .film img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }

  .film-play {
    position: absolute;
    bottom: 2px;
    right: 2px;
    font-size: 9px;
    line-height: 1;
    padding: 2px 3px;
    border-radius: 4px;
    background: rgba(10, 12, 18, 0.82);
    color: #ffffff;
  }

  .edit-panel {
    position: absolute;
    bottom: 14px;
    left: 50%;
    transform: translateX(-50%);
    width: min(440px, calc(100% - 40px));
    padding: 14px;
    border-radius: 16px;
    background: var(--surface);
    color: var(--text);
    border: 1px solid var(--border);
    box-shadow: 0 14px 36px rgba(0, 0, 0, 0.34);
    display: flex;
    flex-direction: column;
    gap: 10px;
    z-index: 8;
  }

  .ep-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: 13px;
  }

  .ep-reset {
    border: 0;
    background: transparent;
    color: var(--accent);
    font-size: 12px;
    font-weight: 700;
  }

  .ep-label {
    font-size: 10px;
    font-weight: 800;
    letter-spacing: 0.06em;
    color: var(--text-muted);
    margin-bottom: -4px;
  }

  .ep-slider {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    font-size: 12px;
    color: var(--text-muted);
  }

  .ep-slider input {
    flex: 1;
    max-width: 240px;
    accent-color: var(--accent);
  }

  .ep-row {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 6px;
  }

  .ep-row .pill-btn {
    padding: 5px 8px;
    font-size: 12px;
  }

  .ep-switch {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 8px 10px;
    border-radius: 10px;
    background: var(--bg);
    border: 1px solid var(--border);
    font-size: 12px;
  }

  .ep-switch div {
    display: flex;
    flex-direction: column;
    gap: 1px;
  }

  .ep-switch span {
    font-size: 11px;
    color: var(--text-muted);
  }

  .ep-estimate {
    display: flex;
    flex-direction: column;
    gap: 2px;
    font-size: 11px;
    color: var(--text-muted);
    text-align: center;
  }

  .ep-estimate strong {
    color: var(--text);
    font-size: 12px;
  }

  .ep-actions {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px;
  }
</style>
