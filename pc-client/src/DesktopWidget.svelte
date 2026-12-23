<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import {
    applyThemeToDocument,
    findPresetBySeed,
    loadSavedTheme,
    subscribeSystemColorScheme,
    type ThemeConfig,
  } from './lib/theme';
  import type { AdbDeviceInfo, HubStatus, MediaStateInfo } from './lib/types';

  interface DesktopWidgetPrefs {
    show_on_boot: boolean;
    pinned: boolean;
    compact: boolean;
  }

  type WidgetTab = 'live' | 'remote' | 'tools';
  type MediaSourceKey = 'tv' | 'phone' | 'pc';

  const QUICK_TV_APPS = [
    { name: 'YouTube', pkg: 'com.google.android.youtube.tv' },
    { name: 'Netflix', pkg: 'com.netflix.ninja' },
    { name: 'Prime', pkg: 'com.amazon.amazonvideo.livingroom' },
    { name: 'Spotify', pkg: 'com.spotify.tv.android' },
    { name: 'Stremio', pkg: 'com.stremio.one' },
    { name: 'Play Store', pkg: 'com.android.vending' },
  ];

  const QUICK_PHONE_APPS = [
    { name: 'YouTube', pkg: 'com.google.android.youtube' },
    { name: 'WhatsApp', pkg: 'com.whatsapp' },
    { name: 'Chrome', pkg: 'com.android.chrome' },
    { name: 'Messages', pkg: 'com.google.android.apps.messaging' },
  ];

  let status = $state<HubStatus | null>(null);
  let adbTargets = $state<AdbDeviceInfo[]>([]);
  let prefs = $state<DesktopWidgetPrefs>({
    show_on_boot: true,
    pinned: false,
    compact: false,
  });
  let themeConfig = $state<ThemeConfig>(loadSavedTheme());

  let activeTab = $state<WidgetTab>('live');
  let remoteTarget = $state<'tv' | 'phone'>('tv');
  let remoteText = $state('');
  let replyDrafts = $state<Record<string, string>>({});
  let toastText = $state('');
  let toastTimer: ReturnType<typeof setTimeout> | null = null;

  let mediaTarget = $state<MediaSourceKey>('tv');
  let mediaTargetManual = false;
  let npAtBottom = $state(readBool('ecosystem_widget_np_bottom', false));
  let npCollapsed = $state(readBool('ecosystem_widget_np_collapsed', false));
  let npDragOffset = $state(0);
  let npDragging = false;
  let npStartY = 0;

  function readBool(key: string, fallback: boolean): boolean {
    try {
      const v = localStorage.getItem(key);
      return v === null ? fallback : v === 'true';
    } catch {
      return fallback;
    }
  }

  function writeBool(key: string, val: boolean) {
    try {
      localStorage.setItem(key, String(val));
    } catch {
      // ignore storage errors
    }
  }

  function showToast(msg: string) {
    toastText = msg;
    if (toastTimer) clearTimeout(toastTimer);
    toastTimer = setTimeout(() => {
      toastText = '';
    }, 2400);
  }

  function startWindowDrag(e: MouseEvent) {
    if (e.button !== 0) return;
    const el = e.target as HTMLElement | null;
    if (el?.closest('button, input, a, select, textarea')) return;
    getCurrentWindow().startDragging().catch(() => {});
  }

  function peerConnected(type: 'phone' | 'tv'): boolean {
    const peer = status?.paired_peers?.find((p) => p.device_type === type);
    const wsUp = peer ? (status?.connected_peer_ids ?? []).includes(peer.device_id) : false;
    const adbUp = adbTargets.some((d) => d.target === type);
    return wsUp || adbUp;
  }

  function resolvePeerId(type: 'phone' | 'tv'): string | null {
    return status?.paired_peers?.find((p) => p.device_type === type)?.device_id ?? null;
  }

  function telemetryFor(type: 'phone' | 'tv') {
    return status?.peer_telemetry?.find((t) => t.device_type === type) ?? null;
  }

  function formatStorageGb(mb?: number | null): string {
    if (mb === null || mb === undefined) return '';
    return mb >= 1024 ? `${(mb / 1024).toFixed(1)} GB free` : `${mb} MB free`;
  }

  function mediaFor(key: MediaSourceKey): MediaStateInfo | null {
    if (!status) return null;
    if (key === 'tv') return status.tv_media ?? null;
    if (key === 'phone') return status.phone_media ?? null;
    return status.current_media ?? null;
  }

  const activeMedia = $derived.by(() => {
    const chosen = mediaFor(mediaTarget);
    if (chosen && chosen.status !== 'stopped' && chosen.title) {
      return { key: mediaTarget, media: chosen };
    }
    const order: MediaSourceKey[] = ['tv', 'phone', 'pc'];
    for (const k of order) {
      const cand = mediaFor(k);
      if (cand && cand.status !== 'stopped' && cand.title) {
        return { key: k, media: cand };
      }
    }
    return { key: mediaTarget, media: chosen };
  });

  function isActiveMedia(key: MediaSourceKey): boolean {
    const m = mediaFor(key);
    return !!m && m.status !== 'stopped' && !!m.title;
  }

  function handleNpSlide(deltaY: number) {
    if (Math.abs(deltaY) < 26) {
      npDragOffset = 0;
      return;
    }
    npDragOffset = 0;
    const isUp = deltaY < 0;
    if (isUp) {
      if (npAtBottom && npCollapsed) npCollapsed = false;
      else if (npAtBottom) npAtBottom = false;
      else if (!npCollapsed) npCollapsed = true;
    } else {
      if (!npAtBottom && npCollapsed) npCollapsed = false;
      else if (!npAtBottom) npAtBottom = true;
      else if (!npCollapsed) npCollapsed = true;
    }
    writeBool('ecosystem_widget_np_bottom', npAtBottom);
    writeBool('ecosystem_widget_np_collapsed', npCollapsed);
  }

  function toggleNpCollapse() {
    npCollapsed = !npCollapsed;
    writeBool('ecosystem_widget_np_collapsed', npCollapsed);
  }

  function toggleNpPosition() {
    npAtBottom = !npAtBottom;
    npCollapsed = false;
    writeBool('ecosystem_widget_np_bottom', npAtBottom);
    writeBool('ecosystem_widget_np_collapsed', npCollapsed);
  }

  function onNpPointerDown(e: PointerEvent) {
    const el = e.target as HTMLElement | null;
    if (el?.closest('button, input, input[type="range"]')) return;
    npDragging = true;
    npStartY = e.clientY;
    npDragOffset = 0;
    try {
      (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    } catch {
      // ignore
    }
  }

  function onNpPointerMove(e: PointerEvent) {
    if (!npDragging) return;
    const dy = e.clientY - npStartY;
    npDragOffset = Math.max(-42, Math.min(42, dy));
  }

  function onNpPointerUp(e: PointerEvent) {
    if (!npDragging) return;
    npDragging = false;
    const dy = e.clientY - npStartY;
    try {
      (e.currentTarget as HTMLElement).releasePointerCapture(e.pointerId);
    } catch {
      // ignore
    }
    handleNpSlide(dy);
  }

  async function refreshAll() {
    try {
      const next = await invoke<HubStatus>('get_hub_status');
      status = next;
      if (next.theme_state) {
        const preset = findPresetBySeed(next.theme_state.seed);
        const synced: ThemeConfig = {
          mode: (next.theme_state.mode as ThemeConfig['mode']) || themeConfig.mode,
          presetId: next.theme_state.preset_id ?? preset.id,
          seed: next.theme_state.seed,
        };
        if (synced.seed !== themeConfig.seed || synced.mode !== themeConfig.mode) {
          themeConfig = synced;
        }
      }
      if (!mediaTargetManual) {
        if (isActiveMedia('tv')) mediaTarget = 'tv';
        else if (isActiveMedia('phone')) mediaTarget = 'phone';
        else if (isActiveMedia('pc')) mediaTarget = 'pc';
      }
    } catch {
      // ignore poll glitch
    }
    try {
      adbTargets = await invoke<AdbDeviceInfo[]>('list_adb_targets');
    } catch {
      // ignore
    }
  }

  async function updateWidgetPrefs(patch: Partial<DesktopWidgetPrefs>) {
    try {
      prefs = await invoke<DesktopWidgetPrefs>('set_desktop_widget_prefs', {
        showOnBoot: patch.show_on_boot ?? null,
        pinned: patch.pinned ?? null,
        compact: patch.compact ?? null,
      });
    } catch (err) {
      showToast(String(err));
    }
  }

  async function controlMediaFor(
    key: MediaSourceKey,
    action: string,
    volume: number | null = null,
  ) {
    try {
      if (key === 'tv') {
        await invoke('control_tv_media', { action, volume });
      } else if (key === 'phone') {
        await invoke('control_phone_media', { action, volume });
      } else {
        await invoke('control_pc_media', { action, volume });
      }
      setTimeout(refreshAll, 160);
    } catch (err) {
      showToast(String(err));
    }
  }

  async function sendRemoteKey(key: string) {
    try {
      await invoke('send_device_key', { target: remoteTarget, key, longPress: false });
    } catch (err) {
      showToast(String(err));
    }
  }

  async function sendRemoteText() {
    const clean = remoteText.trim();
    if (!clean) return;
    try {
      await invoke('send_device_text', { target: remoteTarget, text: clean });
      remoteText = '';
      showToast(`Sent text to ${remoteTarget.toUpperCase()}`);
    } catch (err) {
      showToast(String(err));
    }
  }

  async function pickAndSend(target: 'phone' | 'tv') {
    try {
      const path = await invoke<string | null>('pick_local_file');
      if (!path) return;
      await invoke('send_file_to_device', { target, filePath: path });
      showToast(`Sending file to ${target === 'tv' ? 'Android TV' : 'Phone'}`);
    } catch (err) {
      showToast(String(err));
    }
  }

  async function ring(target: 'phone' | 'tv') {
    try {
      await invoke('ring_device', { target, action: 'ring' });
      showToast(`Pinging ${target === 'tv' ? 'Android TV' : 'Phone'}`);
    } catch (err) {
      showToast(String(err));
    }
  }

  async function toggleAudioSink() {
    try {
      if (status?.audio_sink?.active) {
        await invoke('stop_audio_sink');
        showToast('Audio Sink stopped');
      } else {
        await invoke('start_audio_sink', {
          target: 'phone',
          targetDeviceId: resolvePeerId('phone'),
        });
        showToast('Ecosystem_Audio Sink started');
      }
      await refreshAll();
    } catch (err) {
      showToast(String(err));
    }
  }

  async function toggleCam() {
    try {
      if (status?.camera?.active) {
        await invoke('stop_continuity_camera');
        showToast('Continuity Camera stopped');
      } else {
        await invoke('start_continuity_camera', {
          facing: status?.camera?.facing ?? 'back',
          targetDeviceId: resolvePeerId('phone'),
        });
        showToast('Requested Phone Camera');
      }
      await refreshAll();
    } catch (err) {
      showToast(String(err));
    }
  }

  async function toggleMic() {
    try {
      if (status?.mic?.active) {
        await invoke('stop_continuity_mic');
        showToast('Continuity Mic stopped');
      } else {
        await invoke('start_continuity_mic', {
          targetDeviceId: resolvePeerId('phone'),
        });
        showToast('Requested Phone Mic');
      }
      await refreshAll();
    } catch (err) {
      showToast(String(err));
    }
  }

  async function toggleVoiceSearch() {
    try {
      const active =
        status?.tv_voice?.state === 'listening' ||
        status?.tv_voice?.state === 'transcribing';
      if (active) {
        await invoke('stop_tv_voice_search');
      } else {
        await invoke('start_tv_voice_search', { micMode: null, language: null });
        showToast('Listening for TV Voice Search...');
      }
      await refreshAll();
    } catch (err) {
      showToast(String(err));
    }
  }

  async function replyNotif(id: string) {
    const text = (replyDrafts[id] ?? '').trim();
    if (!text) return;
    try {
      await invoke('reply_notification', { notificationId: id, replyText: text });
      replyDrafts = { ...replyDrafts, [id]: '' };
      showToast('Reply sent');
      await refreshAll();
    } catch (err) {
      showToast(String(err));
    }
  }

  $effect(() => {
    applyThemeToDocument(themeConfig);
  });

  onMount(() => {
    applyThemeToDocument(themeConfig);
    invoke<DesktopWidgetPrefs>('get_desktop_widget_prefs')
      .then((p) => {
        prefs = p;
      })
      .catch(() => {});
    refreshAll();
    const timer = setInterval(refreshAll, 1500);
    const unsubTheme = subscribeSystemColorScheme(() => {
      if (themeConfig.mode === 'system') {
        applyThemeToDocument(themeConfig);
      }
    });
    return () => {
      clearInterval(timer);
      unsubTheme();
      if (toastTimer) clearTimeout(toastTimer);
    };
  });

  const phoneTel = $derived(telemetryFor('phone'));
  const phoneOnline = $derived(peerConnected('phone'));
  const tvOnline = $derived(peerConnected('tv'));
  const onlineCount = $derived((phoneOnline ? 1 : 0) + (tvOnline ? 1 : 0));
</script>

<div class="dw-shell" class:compact={prefs.compact}>
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <header class="dw-header" data-tauri-drag-region onmousedown={startWindowDrag}>
    <div class="dw-brand" data-tauri-drag-region>
      <span class="dw-dot" class:online={onlineCount > 0}></span>
      <span class="dw-title">Ecosystem</span>
      <span class="dw-badge">{onlineCount}/2 live</span>
    </div>
    <div class="dw-hdr-actions">
      <button
        class="dw-icon-btn"
        class:active={prefs.pinned}
        title={prefs.pinned ? 'Unpin from top' : 'Pin above other windows'}
        onclick={() => updateWidgetPrefs({ pinned: !prefs.pinned })}
      >📌</button>
      <button
        class="dw-icon-btn"
        title={prefs.compact ? 'Expand full widget' : 'Compact mini-strip'}
        onclick={() => updateWidgetPrefs({ compact: !prefs.compact })}
      >{prefs.compact ? '▾' : '▴'}</button>
      <button
        class="dw-icon-btn"
        title="Open Full Ecosystem Hub"
        onclick={() => invoke('open_main_hub')}
      >↗</button>
      <button
        class="dw-icon-btn"
        title="Hide Desktop Widget (Ctrl+Shift+E)"
        onclick={() => invoke('toggle_desktop_widget')}
      >×</button>
    </div>
  </header>

  {#if toastText}
    <div class="dw-toast">{toastText}</div>
  {/if}

  {#if prefs.compact}
    {@const cur = activeMedia}
    <div class="dw-compact-body">
      <div class="dw-compact-status">
        <span class="dw-chip" class:on={phoneOnline}>
          📱 {phoneOnline ? `${phoneTel?.battery_pct ?? 100}%` : 'Offline'}
        </span>
        <span class="dw-chip" class:on={tvOnline}>
          📺 {tvOnline ? 'Online' : 'Offline'}
        </span>
        <button
          class="dw-mini-btn accent"
          onclick={() => invoke('toggle_tv_mouse_overlay')}
          title="Ctrl+Shift+M"
        >🖱️ TV Mouse</button>
        <button class="dw-mini-btn" onclick={() => ring('phone')}>🔔 Ring</button>
      </div>
      <div class="dw-compact-media">
        <span class="dw-media-tag">{cur.key.toUpperCase()}</span>
        <span class="dw-compact-track" dir="auto">
          {cur.media?.title ? cur.media.title : 'Nothing playing'}
        </span>
        <button class="dw-mini-btn" onclick={() => controlMediaFor(cur.key, 'previous')}>⏮</button>
        <button class="dw-mini-btn accent" onclick={() => controlMediaFor(cur.key, 'play_pause')}>
          {cur.media?.status === 'playing' ? '⏸' : '▶'}
        </button>
        <button class="dw-mini-btn" onclick={() => controlMediaFor(cur.key, 'next')}>⏭</button>
      </div>
    </div>
  {:else}
    <nav class="dw-tabs" aria-label="Widget Sections">
      <button class:active={activeTab === 'live'} onclick={() => (activeTab = 'live')}>
        Live
      </button>
      <button class:active={activeTab === 'remote'} onclick={() => (activeTab = 'remote')}>
        Remote
      </button>
      <button class:active={activeTab === 'tools'} onclick={() => (activeTab = 'tools')}>
        Tools
      </button>
    </nav>

    <div class="dw-scroll">
      {#if activeTab === 'live'}
        {#snippet nowPlayingSection()}
          {@const cur = activeMedia}
          {@const m = cur.media}
          {@const isPlaying = m?.status === 'playing'}
          <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
          <div
            class="dw-card dw-np-card"
            role="region"
            aria-label="Slideable Now Playing"
            style={`transform: translateY(${npDragOffset}px);`}
            onpointerdown={onNpPointerDown}
            onpointermove={onNpPointerMove}
            onpointerup={onNpPointerUp}
          >
            <div class="dw-drag-handle" title="Slide UP / DOWN to collapse or move">
              <span></span>
            </div>
            <div class="dw-np-top">
              <div class="dw-np-targets">
                {#each (['tv', 'phone', 'pc'] as const) as src}
                  <button
                    class="dw-target-pill"
                    class:selected={cur.key === src}
                    class:live={isActiveMedia(src)}
                    onclick={() => {
                      mediaTargetManual = true;
                      mediaTarget = src;
                    }}
                  >
                    {src.toUpperCase()}
                  </button>
                {/each}
              </div>
              <div class="dw-np-moves">
                <button
                  class="dw-tiny-btn"
                  title={npCollapsed ? 'Expand Now Playing' : 'Collapse Now Playing'}
                  onclick={toggleNpCollapse}
                >{npCollapsed ? '▾' : '▴'}</button>
                <button
                  class="dw-tiny-btn"
                  title={npAtBottom ? 'Move Now Playing up' : 'Move Now Playing down'}
                  onclick={toggleNpPosition}
                >{npAtBottom ? '↑' : '↓'}</button>
              </div>
            </div>

            {#if npCollapsed}
              <div class="dw-np-collapsed-row">
                <span class="dw-track-mini" dir="auto">
                  {m?.title ? m.title : `Ready · ${cur.key.toUpperCase()}`}
                </span>
                <button
                  class="dw-play-btn sm"
                  onclick={() => controlMediaFor(cur.key, 'play_pause')}
                >{isPlaying ? '⏸' : '▶'}</button>
              </div>
            {:else}
              <div class="dw-np-info">
                <div class="dw-track-title" dir="auto">
                  {m?.title ? m.title : `No active media on ${cur.key.toUpperCase()}`}
                </div>
                <div class="dw-track-sub" dir="auto">
                  {m?.artist ? `${m.artist} · ${m.player}` : (m?.player ?? cur.key.toUpperCase())}
                  {m?.status && m.status !== 'stopped' ? ` · ${m.status.toUpperCase()}` : ''}
                </div>
              </div>
              <div class="dw-np-controls">
                <button class="dw-mini-btn" onclick={() => controlMediaFor(cur.key, 'previous')}>⏮</button>
                <button
                  class="dw-play-btn"
                  onclick={() => controlMediaFor(cur.key, 'play_pause')}
                >{isPlaying ? 'Pause' : 'Play'}</button>
                <button class="dw-mini-btn" onclick={() => controlMediaFor(cur.key, 'next')}>⏭</button>
                <button class="dw-mini-btn" onclick={() => controlMediaFor(cur.key, 'volume_mute')}>
                  {m?.muted ? 'Unmute' : 'Mute'}
                </button>
              </div>
              {#if typeof m?.volume === 'number'}
                <div class="dw-vol-row">
                  <span>Vol</span>
                  <input
                    type="range"
                    min="0"
                    max="1"
                    step="0.02"
                    value={m.volume}
                    onchange={(e) =>
                      controlMediaFor(
                        cur.key,
                        'set_volume',
                        Number((e.currentTarget as HTMLInputElement).value),
                      )}
                  />
                  <span>{Math.round(m.volume * 100)}%</span>
                </div>
              {/if}
            {/if}
          </div>
        {/snippet}

        {#if !npAtBottom}
          {@render nowPlayingSection()}
        {/if}

        <!-- Live Device Cards -->
        <div class="dw-devices-grid">
          <div class="dw-device-tile" class:online={phoneOnline}>
            <div class="dw-dev-head">
              <strong>📱 Phone</strong>
              <span class="dw-status-dot" class:on={phoneOnline}></span>
            </div>
            <div class="dw-dev-meta">
              {#if phoneTel}
                {phoneTel.battery_pct}%{phoneTel.charging ? ' ⚡' : ''}
                {phoneTel.wifi_ssid ? ` · ${phoneTel.wifi_ssid}` : ''}
                {#if phoneTel.storage_free_mb}
                  <div>{formatStorageGb(phoneTel.storage_free_mb)}</div>
                {/if}
              {:else}
                {phoneOnline ? 'Encrypted link ready' : 'Standby'}
              {/if}
            </div>
            <div class="dw-dev-actions">
              <button class="dw-tiny-pill" onclick={() => ring('phone')}>Ring</button>
              <button class="dw-tiny-pill" onclick={() => pickAndSend('phone')}>Send</button>
            </div>
          </div>

          <div class="dw-device-tile" class:online={tvOnline}>
            <div class="dw-dev-head">
              <strong>📺 Android TV</strong>
              <span class="dw-status-dot" class:on={tvOnline}></span>
            </div>
            <div class="dw-dev-meta">
              {#if status?.tv_media?.title && status.tv_media.status !== 'stopped'}
                {status.tv_media.player}: {status.tv_media.title}
              {:else}
                {tvOnline ? 'ADB & Encrypted P2P ready' : 'Standby'}
              {/if}
            </div>
            <div class="dw-dev-actions">
              <button class="dw-tiny-pill accent" onclick={() => invoke('toggle_tv_mouse_overlay')}>
                Mouse
              </button>
              <button class="dw-tiny-pill" onclick={() => pickAndSend('tv')}>Send</button>
            </div>
          </div>
        </div>

        <!-- Pending File Transfers -->
        {#if (status?.pending_transfers?.length ?? 0) > 0}
          <div class="dw-card dw-alert">
            <strong>Incoming File Requests</strong>
            {#each status!.pending_transfers! as req}
              <div class="dw-notif-item">
                <div class="dw-notif-body">
                  <strong>{req.name}</strong>
                  <span>{(req.size / (1024 * 1024)).toFixed(1)} MB</span>
                </div>
                <div class="dw-pill-row">
                  <button
                    class="dw-mini-btn accent"
                    onclick={() =>
                      invoke('resolve_transfer_prompt', {
                        transferId: req.transfer_id,
                        approved: true,
                      }).then(refreshAll)}
                  >Accept</button>
                  <button
                    class="dw-mini-btn"
                    onclick={() =>
                      invoke('resolve_transfer_prompt', {
                        transferId: req.transfer_id,
                        approved: false,
                      }).then(refreshAll)}
                  >Reject</button>
                </div>
              </div>
            {/each}
          </div>
        {/if}

        <!-- Recent Phone Notifications -->
        <div class="dw-card">
          <div class="dw-card-head">
            <strong>Notifications</strong>
            {#if (status?.recent_notifications?.length ?? 0) > 0}
              <button
                class="dw-tiny-btn"
                onclick={() => invoke('clear_notifications').then(refreshAll)}
              >Clear</button>
            {/if}
          </div>
          {#if !status?.recent_notifications || status.recent_notifications.length === 0}
            <div class="dw-muted">No recent phone notifications</div>
          {:else}
            {#each status.recent_notifications.slice(0, 4) as n}
              <div class="dw-notif-item">
                <div class="dw-notif-head">
                  <span class="dw-app-name">{n.app_name}</span>
                  <button
                    class="dw-tiny-btn"
                    onclick={() =>
                      invoke('dismiss_notification', { notificationId: n.notification_id }).then(
                        refreshAll,
                      )}
                  >×</button>
                </div>
                <div class="dw-notif-title">{n.title}</div>
                {#if n.body}
                  <div class="dw-notif-text">{n.body}</div>
                {/if}
                {#if n.can_reply}
                  <form
                    class="dw-inline-form"
                    onsubmit={(e) => {
                      e.preventDefault();
                      replyNotif(n.notification_id);
                    }}
                  >
                    <input
                      type="text"
                      placeholder="Reply..."
                      value={replyDrafts[n.notification_id] ?? ''}
                      oninput={(e) => {
                        replyDrafts = {
                          ...replyDrafts,
                          [n.notification_id]: (e.currentTarget as HTMLInputElement).value,
                        };
                      }}
                    />
                    <button type="submit" class="dw-mini-btn accent">Send</button>
                  </form>
                {/if}
              </div>
            {/each}
          {/if}
        </div>

        <!-- Latest Clipboard -->
        {#if (status?.clipboard_history?.length ?? 0) > 0}
          {@const topClip = status!.clipboard_history![0]}
          <div class="dw-card">
            <div class="dw-card-head">
              <strong>Latest Clipboard</strong>
              <div class="dw-pill-row">
                <button
                  class="dw-tiny-pill"
                  onclick={() =>
                    invoke('apply_clipboard_history_item', { id: topClip.id, resend: false }).then(
                      () => showToast('Copied'),
                    )}
                >Copy</button>
                <button
                  class="dw-tiny-pill accent"
                  onclick={() =>
                    invoke('apply_clipboard_history_item', { id: topClip.id, resend: true }).then(
                      () => showToast('Synced'),
                    )}
                >Push</button>
              </div>
            </div>
            <div class="dw-notif-text">{topClip.preview}</div>
          </div>
        {/if}

        {#if npAtBottom}
          {@render nowPlayingSection()}
        {/if}
      {:else if activeTab === 'remote'}
        <div class="dw-card">
          <div class="dw-card-head">
            <strong>Control Target</strong>
            <div class="dw-seg">
              <button
                class:active={remoteTarget === 'tv'}
                onclick={() => (remoteTarget = 'tv')}
              >Android TV</button>
              <button
                class:active={remoteTarget === 'phone'}
                onclick={() => (remoteTarget = 'phone')}
              >Phone</button>
            </div>
          </div>

          {#if remoteTarget === 'tv'}
            <div class="dw-pill-row" style="margin-bottom: 8px;">
              <button
                class="dw-mini-btn accent"
                style="flex: 1;"
                onclick={() => invoke('toggle_tv_mouse_overlay')}
              >🖱️ Use PC Mouse (Ctrl+Shift+M)</button>
              <button
                class="dw-mini-btn"
                onclick={() => invoke('hide_device_mouse', { target: 'tv' })}
              >Hide</button>
              <button
                class="dw-mini-btn"
                class:accent={status?.tv_voice?.state === 'listening'}
                onclick={toggleVoiceSearch}
              >🎙️</button>
            </div>
          {/if}

          <div class="dw-dpad">
            <div></div>
            <button class="dw-dpad-btn" onclick={() => sendRemoteKey('DpadUp')}>▲</button>
            <div></div>
            <button class="dw-dpad-btn" onclick={() => sendRemoteKey('DpadLeft')}>◀</button>
            <button class="dw-dpad-btn ok" onclick={() => sendRemoteKey('DpadCenter')}>OK</button>
            <button class="dw-dpad-btn" onclick={() => sendRemoteKey('DpadRight')}>▶</button>
            <div></div>
            <button class="dw-dpad-btn" onclick={() => sendRemoteKey('DpadDown')}>▼</button>
            <div></div>
          </div>

          <div class="dw-nav-grid">
            <button class="dw-mini-btn" onclick={() => sendRemoteKey('Back')}>Back</button>
            <button class="dw-mini-btn" onclick={() => sendRemoteKey('Home')}>Home</button>
            <button class="dw-mini-btn" onclick={() => sendRemoteKey('VolumeDown')}>Vol −</button>
            <button class="dw-mini-btn" onclick={() => sendRemoteKey('VolumeUp')}>Vol +</button>
          </div>

          <form
            class="dw-inline-form"
            onsubmit={(e) => {
              e.preventDefault();
              sendRemoteText();
            }}
          >
            <input
              type="text"
              bind:value={remoteText}
              placeholder={`Type on ${remoteTarget === 'tv' ? 'Android TV' : 'Phone'}...`}
            />
            <button type="submit" class="dw-mini-btn accent">Send</button>
          </form>
        </div>

        <div class="dw-card">
          <strong style="display:block; margin-bottom:6px;">Quick Apps</strong>
          <div class="dw-apps-wrap">
            {#each remoteTarget === 'tv' ? QUICK_TV_APPS : QUICK_PHONE_APPS as app}
              <button
                class="dw-tiny-pill"
                onclick={() =>
                  invoke('launch_device_app', {
                    target: remoteTarget,
                    packageName: app.pkg,
                  })
                    .then(() => showToast(`Opened ${app.name}`))
                    .catch((e) => showToast(String(e)))}
              >{app.name}</button>
            {/each}
          </div>
        </div>
      {:else}
        <div class="dw-tools-grid">
          <button class="dw-tool-btn accent" onclick={() => pickAndSend('phone')}>
            📁 Send File → Phone
          </button>
          <button class="dw-tool-btn accent" onclick={() => pickAndSend('tv')}>
            📺 Send File → TV
          </button>
          <button class="dw-tool-btn" onclick={() => ring('phone')}>
            🔔 Ring Phone
          </button>
          <button class="dw-tool-btn" onclick={() => ring('tv')}>
            📣 Ping TV
          </button>
          <button
            class="dw-tool-btn"
            onclick={() => invoke('open_live_mirror', { target: 'tv' }).catch((e) => showToast(String(e)))}
          >
            🖥️ Mirror TV
          </button>
          <button
            class="dw-tool-btn"
            onclick={() => invoke('open_live_mirror', { target: 'phone' }).catch((e) => showToast(String(e)))}
          >
            📱 Mirror Phone
          </button>
          <button
            class="dw-tool-btn"
            onclick={() =>
              invoke('request_phone_capture', {
                mode: 'photo',
                facing: 'back',
                targetDeviceId: resolvePeerId('phone'),
              }).then(() => showToast('Requested Phone photo'))}
          >
            📷 Snap Photo
          </button>
          <button
            class="dw-tool-btn"
            onclick={() =>
              invoke('request_phone_capture', {
                mode: 'document',
                facing: 'back',
                targetDeviceId: resolvePeerId('phone'),
              }).then(() => showToast('Requested doc scan'))}
          >
            📄 Scan Doc
          </button>
          <button
            class="dw-tool-btn"
            class:accent={status?.audio_sink?.active}
            onclick={toggleAudioSink}
          >
            🔊 {status?.audio_sink?.active ? 'Stop Audio' : 'Audio Sink'}
          </button>
          <button
            class="dw-tool-btn"
            class:accent={status?.camera?.active}
            onclick={toggleCam}
          >
            🎥 {status?.camera?.active ? 'Stop Cam' : 'Phone Cam'}
          </button>
          <button
            class="dw-tool-btn"
            class:accent={status?.mic?.active}
            onclick={toggleMic}
          >
            🎤 {status?.mic?.active ? 'Stop Mic' : 'Phone Mic'}
          </button>
          <button
            class="dw-tool-btn"
            onclick={() =>
              invoke<string>('cast_clipboard_url')
                .then((u) => showToast(`Cast ${u}`))
                .catch((e) => showToast(String(e)))}
          >
            🚀 Cast Clipboard
          </button>
          <button class="dw-tool-btn" onclick={() => invoke('open_received_folder')}>
            📂 Downloads
          </button>
          <button class="dw-tool-btn" onclick={() => invoke('open_main_hub')}>
            ⚙️ Full Hub
          </button>
        </div>

        <label class="dw-card dw-boot-toggle">
          <input
            type="checkbox"
            checked={prefs.show_on_boot}
            onchange={(e) =>
              updateWidgetPrefs({
                show_on_boot: (e.currentTarget as HTMLInputElement).checked,
              })}
          />
          <span>Show Desktop Widget automatically on startup</span>
        </label>
      {/if}
    </div>
  {/if}
</div>

<style>
  .dw-shell {
    width: 100vw;
    height: 100vh;
    display: flex;
    flex-direction: column;
    border-radius: 22px;
    background: color-mix(in srgb, var(--md-sys-color-surface) 92%, transparent);
    color: var(--md-sys-color-on-surface);
    border: 1px solid color-mix(in srgb, var(--md-sys-color-outline-variant) 55%, transparent);
    box-shadow: 0 18px 42px rgba(0, 0, 0, 0.28);
    backdrop-filter: blur(18px);
    overflow: hidden;
    font-family: inherit;
  }

  .dw-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 10px 12px 8px;
    cursor: grab;
    user-select: none;
    background: color-mix(in srgb, var(--md-sys-color-surface-container-low) 72%, transparent);
    border-bottom: 1px solid color-mix(in srgb, var(--md-sys-color-outline-variant) 35%, transparent);
  }

  .dw-brand {
    display: flex;
    align-items: center;
    gap: 7px;
  }

  .dw-dot {
    width: 8px;
    height: 8px;
    border-radius: 999px;
    background: #94a3b8;
  }

  .dw-dot.online {
    background: #22c55e;
    box-shadow: 0 0 8px rgba(34, 197, 94, 0.7);
  }

  .dw-title {
    font-size: 13px;
    font-weight: 800;
  }

  .dw-badge {
    font-size: 10px;
    font-weight: 700;
    padding: 2px 7px;
    border-radius: 999px;
    background: var(--md-sys-color-secondary-container);
    color: var(--md-sys-color-on-secondary-container);
  }

  .dw-hdr-actions {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .dw-icon-btn {
    border: none;
    background: color-mix(in srgb, var(--md-sys-color-surface-container-highest) 70%, transparent);
    color: var(--md-sys-color-on-surface);
    width: 26px;
    height: 26px;
    border-radius: 999px;
    cursor: pointer;
    font-size: 12px;
    font-weight: 700;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .dw-icon-btn.active {
    background: var(--md-sys-color-primary);
    color: var(--md-sys-color-on-primary);
  }

  .dw-toast {
    margin: 6px 12px 0;
    padding: 5px 10px;
    border-radius: 999px;
    background: var(--md-sys-color-inverse-surface);
    color: var(--md-sys-color-inverse-on-surface);
    font-size: 11px;
    font-weight: 700;
    text-align: center;
  }

  .dw-compact-body {
    padding: 8px 12px 10px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .dw-compact-status,
  .dw-compact-media {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .dw-chip {
    font-size: 11px;
    font-weight: 700;
    padding: 4px 8px;
    border-radius: 999px;
    background: var(--md-sys-color-surface-container-high);
    color: var(--md-sys-color-on-surface-variant);
  }

  .dw-chip.on {
    background: var(--md-sys-color-secondary-container);
    color: var(--md-sys-color-on-secondary-container);
  }

  .dw-media-tag {
    font-size: 10px;
    font-weight: 900;
    padding: 3px 7px;
    border-radius: 999px;
    background: var(--md-sys-color-primary-container);
    color: var(--md-sys-color-on-primary-container);
  }

  .dw-compact-track {
    flex: 1;
    min-width: 0;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    font-size: 12px;
    font-weight: 700;
  }

  .dw-tabs {
    display: flex;
    gap: 6px;
    padding: 8px 12px 4px;
  }

  .dw-tabs button {
    flex: 1;
    border: none;
    border-radius: 999px;
    padding: 6px 10px;
    font-size: 12px;
    font-weight: 700;
    cursor: pointer;
    background: var(--md-sys-color-surface-container-high);
    color: var(--md-sys-color-on-surface-variant);
  }

  .dw-tabs button.active {
    background: var(--md-sys-color-primary);
    color: var(--md-sys-color-on-primary);
  }

  .dw-scroll {
    flex: 1;
    overflow-y: auto;
    padding: 8px 12px 12px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .dw-card {
    background: var(--md-sys-color-surface-container-lowest);
    border: 1px solid color-mix(in srgb, var(--md-sys-color-outline-variant) 42%, transparent);
    border-radius: 18px;
    padding: 10px 12px;
    font-size: 12px;
  }

  .dw-np-card {
    cursor: grab;
    touch-action: none;
    transition: transform 150ms ease-out;
  }

  .dw-drag-handle {
    display: flex;
    justify-content: center;
    margin-bottom: 6px;
  }

  .dw-drag-handle span {
    width: 34px;
    height: 4px;
    border-radius: 999px;
    background: color-mix(in srgb, var(--md-sys-color-on-surface-variant) 35%, transparent);
  }

  .dw-np-top,
  .dw-card-head,
  .dw-dev-head,
  .dw-notif-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }

  .dw-np-targets,
  .dw-np-moves,
  .dw-pill-row,
  .dw-dev-actions {
    display: flex;
    align-items: center;
    gap: 5px;
    flex-wrap: wrap;
  }

  .dw-target-pill,
  .dw-tiny-pill {
    border: 1px solid color-mix(in srgb, var(--md-sys-color-outline-variant) 45%, transparent);
    background: var(--md-sys-color-surface-container-low);
    color: var(--md-sys-color-on-surface);
    border-radius: 999px;
    padding: 3px 8px;
    font-size: 10px;
    font-weight: 800;
    cursor: pointer;
  }

  .dw-target-pill.live {
    border-color: var(--md-sys-color-secondary);
  }

  .dw-target-pill.selected,
  .dw-tiny-pill.accent {
    background: var(--md-sys-color-primary);
    color: var(--md-sys-color-on-primary);
    border-color: transparent;
  }

  .dw-tiny-btn {
    border: none;
    background: var(--md-sys-color-surface-container-high);
    color: var(--md-sys-color-on-surface);
    border-radius: 999px;
    padding: 2px 7px;
    font-size: 11px;
    font-weight: 700;
    cursor: pointer;
  }

  .dw-np-collapsed-row {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 6px;
  }

  .dw-track-mini {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: 700;
  }

  .dw-np-info {
    margin: 7px 0;
  }

  .dw-track-title {
    font-size: 13px;
    font-weight: 800;
    line-height: 1.25;
  }

  .dw-track-sub,
  .dw-muted,
  .dw-dev-meta,
  .dw-notif-text {
    font-size: 11px;
    color: var(--md-sys-color-on-surface-variant);
  }

  .dw-np-controls {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .dw-play-btn {
    flex: 1;
    border: none;
    border-radius: 999px;
    padding: 6px 12px;
    font-size: 12px;
    font-weight: 800;
    cursor: pointer;
    background: var(--md-sys-color-primary);
    color: var(--md-sys-color-on-primary);
  }

  .dw-play-btn.sm {
    flex: 0 0 auto;
    padding: 4px 10px;
  }

  .dw-mini-btn {
    border: none;
    border-radius: 999px;
    padding: 6px 9px;
    font-size: 11px;
    font-weight: 700;
    cursor: pointer;
    background: var(--md-sys-color-surface-container-high);
    color: var(--md-sys-color-on-surface);
  }

  .dw-mini-btn.accent {
    background: var(--md-sys-color-primary);
    color: var(--md-sys-color-on-primary);
  }

  .dw-vol-row {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 8px;
    font-size: 11px;
    font-weight: 700;
  }

  .dw-vol-row input[type='range'] {
    flex: 1;
  }

  .dw-devices-grid {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px;
  }

  .dw-device-tile {
    background: var(--md-sys-color-surface-container-lowest);
    border: 1px solid color-mix(in srgb, var(--md-sys-color-outline-variant) 42%, transparent);
    border-radius: 16px;
    padding: 9px 10px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .dw-status-dot {
    width: 8px;
    height: 8px;
    border-radius: 999px;
    background: #94a3b8;
  }

  .dw-status-dot.on {
    background: #22c55e;
  }

  .dw-alert {
    border-color: var(--md-sys-color-tertiary);
    background: var(--md-sys-color-tertiary-container);
    color: var(--md-sys-color-on-tertiary-container);
  }

  .dw-notif-item {
    padding-top: 7px;
    margin-top: 7px;
    border-top: 1px solid color-mix(in srgb, var(--md-sys-color-outline-variant) 30%, transparent);
  }

  .dw-app-name {
    font-size: 10px;
    font-weight: 800;
    color: var(--md-sys-color-primary);
  }

  .dw-notif-title {
    font-size: 12px;
    font-weight: 700;
  }

  .dw-inline-form {
    display: flex;
    gap: 6px;
    margin-top: 6px;
  }

  .dw-inline-form input {
    flex: 1;
    min-width: 0;
    border-radius: 999px;
    border: 1px solid color-mix(in srgb, var(--md-sys-color-outline-variant) 55%, transparent);
    background: var(--md-sys-color-surface-container-low);
    color: var(--md-sys-color-on-surface);
    padding: 5px 10px;
    font-size: 11px;
  }

  .dw-seg {
    display: inline-flex;
    background: var(--md-sys-color-surface-container-high);
    border-radius: 999px;
    padding: 2px;
  }

  .dw-seg button {
    border: none;
    background: transparent;
    color: var(--md-sys-color-on-surface-variant);
    border-radius: 999px;
    padding: 3px 9px;
    font-size: 11px;
    font-weight: 700;
    cursor: pointer;
  }

  .dw-seg button.active {
    background: var(--md-sys-color-primary);
    color: var(--md-sys-color-on-primary);
  }

  .dw-dpad {
    display: grid;
    grid-template-columns: repeat(3, 56px);
    gap: 6px;
    justify-content: center;
    margin: 8px 0;
  }

  .dw-dpad-btn {
    height: 40px;
    border: none;
    border-radius: 14px;
    background: var(--md-sys-color-surface-container-high);
    color: var(--md-sys-color-on-surface);
    font-size: 14px;
    font-weight: 800;
    cursor: pointer;
  }

  .dw-dpad-btn.ok {
    border-radius: 999px;
    background: var(--md-sys-color-primary);
    color: var(--md-sys-color-on-primary);
  }

  .dw-nav-grid {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 6px;
    margin-bottom: 4px;
  }

  .dw-apps-wrap {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .dw-tools-grid {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px;
  }

  .dw-tool-btn {
    border: 1px solid color-mix(in srgb, var(--md-sys-color-outline-variant) 42%, transparent);
    background: var(--md-sys-color-surface-container-lowest);
    color: var(--md-sys-color-on-surface);
    border-radius: 16px;
    padding: 10px;
    font-size: 12px;
    font-weight: 700;
    cursor: pointer;
    text-align: left;
  }

  .dw-tool-btn.accent {
    background: var(--md-sys-color-primary-container);
    color: var(--md-sys-color-on-primary-container);
    border-color: transparent;
  }

  .dw-boot-toggle {
    display: flex;
    align-items: center;
    gap: 8px;
    font-weight: 600;
    cursor: pointer;
  }
</style>
