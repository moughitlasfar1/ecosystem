<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { getCurrentWebview } from '@tauri-apps/api/webview';
  import DeviceStrip, { type TargetDevice } from './components/DeviceStrip.svelte';
  import UnifiedMediaCard from './components/UnifiedMediaCard.svelte';
  import ClipboardQuickDrop from './components/ClipboardQuickDrop.svelte';
  import AdvancedDrawer from './components/AdvancedDrawer.svelte';
  import SetupChecklistCard from './components/SetupChecklistCard.svelte';
  import {
    chooseSmartInitialTarget,
    ConnectionGraceController,
  } from './lib/connection_grace';
  import { middleTruncate } from './lib/format';
  import {
    loadPcSetupDismissed,
    savePcSetupDismissed,
    shouldShowPcSetupChecklist,
  } from './lib/onboarding';
  import {
    applyThemeToDocument,
    findPresetById,
    findPresetBySeed,
    loadSavedTheme,
    saveTheme,
    subscribeSystemColorScheme,
    type ThemeConfig,
    type ThemeMode,
    type ThemePreset,
  } from './lib/theme';
  import type {
    AdbDeviceInfo,
    HubStatus,
    MediaStateInfo,
    PairedPeer,
    SharedFileEntry,
  } from './lib/types';

  const THEME_SYNC_STORAGE_KEY = 'ecosystem_theme_sync_enabled';

  function loadThemeSyncEnabled(): boolean {
    try {
      const raw = localStorage.getItem(THEME_SYNC_STORAGE_KEY);
      return raw === null ? true : raw === 'true';
    } catch {
      return true;
    }
  }

  let status = $state<HubStatus | null>(null);
  let adbTargets = $state<AdbDeviceInfo[]>([]);
  let receivedFiles = $state<SharedFileEntry[]>([]);
  let activeTarget = $state<TargetDevice>('pc');
  let userSelectedTarget = false;
  let phoneDisplayOnline = $state(false);
  let tvDisplayOnline = $state(false);
  const phoneGrace = new ConnectionGraceController((ok) => {
    phoneDisplayOnline = ok;
  }, 3000);
  const tvGrace = new ConnectionGraceController((ok) => {
    tvDisplayOnline = ok;
  }, 3000);
  let didAutoPickTarget = false;
  let drawerOpen = $state(false);
  let dragHovering = $state(false);
  let popoverShortcut = $state('Super+E');
  let setupDismissed = $state<boolean>(loadPcSetupDismissed());
  let forceSetupOpen = $state(false);
  let toastText = $state('');
  let toastTimer: ReturnType<typeof setTimeout> | null = null;

  let themeConfig = $state<ThemeConfig>(loadSavedTheme());
  let themeSyncEnabled = $state<boolean>(loadThemeSyncEnabled());
  let lastAppliedRemoteThemeTs = 0;

  $effect(() => {
    applyThemeToDocument(themeConfig);
  });

  const pairedPhone = $derived<PairedPeer | undefined>(
    status?.paired_peers?.find((p) => p.device_type === 'phone'),
  );
  const pairedTv = $derived<PairedPeer | undefined>(
    status?.paired_peers?.find((p) => p.device_type === 'tv'),
  );

  const phoneOnline = $derived.by(() => {
    const wsUp = pairedPhone
      ? (status?.connected_peer_ids ?? []).includes(pairedPhone.device_id)
      : false;
    const adbUp = adbTargets.some((d) => d.target === 'phone');
    return wsUp || adbUp;
  });

  const tvOnline = $derived.by(() => {
    const wsUp = pairedTv
      ? (status?.connected_peer_ids ?? []).includes(pairedTv.device_id)
      : false;
    const adbUp = adbTargets.some((d) => d.target === 'tv');
    return wsUp || adbUp;
  });

  const anyConnected = $derived(phoneDisplayOnline || tvDisplayOnline);

  const devices = $derived([
    { id: 'pc' as TargetDevice, label: 'CachyOS', connected: true },
    { id: 'phone' as TargetDevice, label: pairedPhone?.device_name || 'Pixel 9', connected: phoneDisplayOnline },
    { id: 'tv' as TargetDevice, label: pairedTv?.device_name || 'Smart TV', connected: tvDisplayOnline },
  ]);

  const activeDeviceLabel = $derived(
    devices.find((d) => d.id === activeTarget)?.label ?? 'CachyOS',
  );

  const activeMedia = $derived.by<MediaStateInfo | null>(() => {
    if (!status) return null;
    if (activeTarget === 'tv') return status.tv_media ?? null;
    if (activeTarget === 'phone') return status.phone_media ?? null;
    return status.current_media ?? null;
  });

  const activeOnline = $derived(
    activeTarget === 'pc' ? true : activeTarget === 'phone' ? phoneDisplayOnline : tvDisplayOnline,
  );

  const attentionCount = $derived(
    (status?.pending_pairs?.length ?? 0) + (status?.pending_transfers?.length ?? 0),
  );

  const showSetupChecklist = $derived(
    shouldShowPcSetupChecklist({
      hasPairedPeer: (status?.paired_peers?.length ?? 0) > 0,
      dismissed: setupDismissed,
      forceOpen: forceSetupOpen,
    }),
  );

  function dismissSetupChecklist() {
    setupDismissed = true;
    forceSetupOpen = false;
    savePcSetupDismissed(true);
  }

  function reopenSetupChecklist() {
    drawerOpen = false;
    forceSetupOpen = true;
  }

  function showToast(msg: string) {
    toastText = msg;
    if (toastTimer) clearTimeout(toastTimer);
    toastTimer = setTimeout(() => {
      toastText = '';
    }, 2200);
  }

  function applyRemoteThemeIfNeeded(next: HubStatus) {
    if (!themeSyncEnabled) return;
    const rt = next.theme_state;
    if (!rt || rt.source_device_id === next.device_id) return;
    if (rt.updated_at <= lastAppliedRemoteThemeTs) return;
    lastAppliedRemoteThemeTs = rt.updated_at;
    const mode: ThemeMode =
      rt.mode === 'light' || rt.mode === 'dark' || rt.mode === 'system'
        ? rt.mode
        : themeConfig.mode;
    const preset = findPresetById(rt.preset_id) ?? findPresetBySeed(rt.seed);
    const updated: ThemeConfig = {
      mode,
      seed: (rt.seed | 0xff000000) >>> 0,
      presetId: preset?.id ?? rt.preset_id ?? 'custom',
    };
    themeConfig = updated;
    saveTheme(updated);
    applyThemeToDocument(updated);
  }

  async function refreshAll() {
    try {
      const [nextStatus, nextAdb, nextFiles] = await Promise.all([
        invoke<HubStatus>('get_hub_status'),
        invoke<AdbDeviceInfo[]>('list_adb_targets').catch(() => [] as AdbDeviceInfo[]),
        invoke<SharedFileEntry[]>('list_received_files').catch(() => [] as SharedFileEntry[]),
      ]);
      status = nextStatus;
      adbTargets = nextAdb;
      receivedFiles = nextFiles;
      applyRemoteThemeIfNeeded(nextStatus);
      const rawPhoneUp =
        (pairedPhone ? (nextStatus.connected_peer_ids ?? []).includes(pairedPhone.device_id) : false) ||
        nextAdb.some((d) => d.target === 'phone');
      const rawTvUp =
        (pairedTv ? (nextStatus.connected_peer_ids ?? []).includes(pairedTv.device_id) : false) ||
        nextAdb.some((d) => d.target === 'tv');
      phoneGrace.update(rawPhoneUp);
      tvGrace.update(rawTvUp);
      if (!didAutoPickTarget && !userSelectedTarget) {
        didAutoPickTarget = true;
        activeTarget = chooseSmartInitialTarget({
          tvPlaying: nextStatus.tv_media?.status === 'playing',
          pcPlaying: nextStatus.current_media?.status === 'playing',
          pcConnected: true,
          tvConnected: rawTvUp,
        });
      }
    } catch {
      // Ignore transient poll errors during shutdown
    }
  }

  async function applyAndSyncTheme(next: ThemeConfig) {
    themeConfig = next;
    saveTheme(next);
    applyThemeToDocument(next);
    if (!themeSyncEnabled) return;
    try {
      await invoke('sync_theme', {
        seed: next.seed,
        mode: next.mode,
        useDynamicColor: false,
        presetId: next.presetId,
      });
    } catch {
      // Ignore if offline or outside Tauri
    }
  }

  function handleToggleThemeSync(enabled: boolean) {
    themeSyncEnabled = enabled;
    try {
      localStorage.setItem(THEME_SYNC_STORAGE_KEY, String(enabled));
    } catch {
      // Ignore storage failures
    }
    if (enabled) {
      applyAndSyncTheme(themeConfig);
      showToast('Theme sync enabled');
    } else {
      showToast('Theme sync paused');
    }
  }

  function handleChangeThemeMode(mode: ThemeMode) {
    applyAndSyncTheme({ ...themeConfig, mode });
  }

  function handleSelectThemePreset(preset: ThemePreset) {
    applyAndSyncTheme({ ...themeConfig, presetId: preset.id, seed: preset.seed });
  }

  async function invokeMedia(
    action: string,
    volume: number | null,
    positionMs: number | null = null,
  ) {
    const cmd =
      activeTarget === 'tv'
        ? 'control_tv_media'
        : activeTarget === 'phone'
          ? 'control_phone_media'
          : 'control_pc_media';
    try {
      await invoke(cmd, { action, volume, positionMs });
      setTimeout(refreshAll, 140);
    } catch (e) {
      showToast(String(e));
    }
  }

  function handleMediaAction(
    action: 'previous' | 'play_pause' | 'next' | 'volume_mute' | 'rewind' | 'fast_forward',
  ) {
    invokeMedia(action, null, null);
  }

  function handleVolumeChange(volume: number) {
    invokeMedia('set_volume', volume, null);
  }

  function handleSeek(positionMs: number) {
    invokeMedia('seek', null, positionMs);
  }

  async function handleHandoff(toTarget: 'pc' | 'phone' | 'tv') {
    try {
      const msg =
        toTarget === 'pc'
          ? await invoke<string>('handoff_tv_media_to_pc')
          : await invoke<string>('handoff_current_media', { target: toTarget });
      showToast(msg);
      refreshAll();
    } catch (e) {
      showToast(String(e));
    }
  }

  async function handleCopyClip(id: string) {
    try {
      await invoke('apply_clipboard_history_item', { id, resend: false });
      showToast('Copied to clipboard');
    } catch (e) {
      showToast(String(e));
    }
  }

  async function handleSendClip(id: string) {
    try {
      await invoke('apply_clipboard_history_item', { id, resend: true });
      showToast(activeTarget === 'pc' ? 'Synced to devices' : `Sent to ${activeDeviceLabel}`);
    } catch (e) {
      showToast(String(e));
    }
  }

  async function sendFilePaths(paths: string[]) {
    if (!paths.length) return;
    const target = activeTarget === 'tv' ? 'tv' : 'phone';
    const label = target === 'tv' ? 'Smart TV' : 'Pixel 9';
    for (const filePath of paths) {
      try {
        await invoke('send_file_to_device', { target, filePath });
        const base = filePath.split(/[\\/]/).pop() ?? filePath;
        showToast(`Sending ${middleTruncate(base, 22)} → ${label}`);
      } catch (e) {
        showToast(String(e));
      }
    }
    refreshAll();
  }

  async function handlePickAndSendFile() {
    try {
      const picked = await invoke<string | null>('pick_local_file');
      if (picked) {
        await sendFilePaths([picked]);
      }
    } catch (e) {
      showToast(String(e));
    }
  }

  async function resolveUrgentTransfer(transferId: string, approved: boolean) {
    try {
      await invoke('resolve_transfer_prompt', { transferId, approved });
      showToast(approved ? 'Transfer accepted' : 'Transfer rejected');
      refreshAll();
    } catch (e) {
      showToast(String(e));
    }
  }

  function handleHidePopover() {
    invoke('hide_main_popover').catch(() => {});
  }

  function handleKeyDown(e: KeyboardEvent) {
    const el = e.target as HTMLElement | null;
    const typing =
      el?.tagName === 'INPUT' ||
      el?.tagName === 'TEXTAREA' ||
      el?.tagName === 'SELECT' ||
      el?.isContentEditable;

    // Instant zero-animation feedback for all keyboard-initiated actions
    document.documentElement.dataset.inputMode = 'keyboard';

    if (e.key === 'Escape') {
      e.preventDefault();
      if (drawerOpen) {
        drawerOpen = false;
      } else {
        handleHidePopover();
      }
      return;
    }

    if (typing) return;

    if (e.key === ' ' || e.code === 'Space') {
      e.preventDefault();
      if (activeOnline) invokeMedia('play_pause', null);
      return;
    }
    if (e.key === 'm' || e.key === 'M') {
      e.preventDefault();
      if (activeOnline) invokeMedia('volume_mute', null);
      return;
    }
    if (e.key === '1') {
      activeTarget = 'pc';
    } else if (e.key === '2') {
      activeTarget = 'phone';
    } else if (e.key === '3') {
      activeTarget = 'tv';
    }
  }

  function handlePointerDown() {
    delete document.documentElement.dataset.inputMode;
  }

  onMount(() => {
    invoke<string>('get_popover_shortcut_label')
      .then((lbl) => {
        if (lbl) popoverShortcut = lbl;
      })
      .catch(() => {});

    refreshAll();
    const poll = setInterval(refreshAll, 2000);
    const unsubscribeScheme = subscribeSystemColorScheme(() => {
      if (themeConfig.mode === 'system') applyThemeToDocument(themeConfig);
    });

    window.addEventListener('keydown', handleKeyDown, true);
    window.addEventListener('pointerdown', handlePointerDown, true);

    let unlistenDrop: (() => void) | null = null;
    getCurrentWebview()
      .onDragDropEvent((event) => {
        if (event.payload.type === 'enter' || event.payload.type === 'over') {
          dragHovering = true;
        } else if (event.payload.type === 'drop') {
          dragHovering = false;
          sendFilePaths(event.payload.paths ?? []);
        } else {
          dragHovering = false;
        }
      })
      .then((fn) => {
        unlistenDrop = fn;
      })
      .catch(() => {});

    return () => {
      clearInterval(poll);
      phoneGrace.dispose();
      tvGrace.dispose();
      unsubscribeScheme();
      window.removeEventListener('keydown', handleKeyDown, true);
      window.removeEventListener('pointerdown', handlePointerDown, true);
      if (unlistenDrop) unlistenDrop();
      if (toastTimer) clearTimeout(toastTimer);
    };
  });
</script>

<div class="popover-shell">
  <DeviceStrip
    {activeTarget}
    {devices}
    {anyConnected}
    {attentionCount}
    {drawerOpen}
    onSelectTarget={(t) => {
      userSelectedTarget = true;
      activeTarget = t;
    }}
    onToggleDrawer={() => (drawerOpen = !drawerOpen)}
    onClose={handleHidePopover}
  />

  <main class="zones">
    {#if showSetupChecklist && status}
      <SetupChecklistCard
        {status}
        {popoverShortcut}
        onDismiss={dismissSetupChecklist}
        onOpenNetworkDrawer={() => (drawerOpen = true)}
        onRefresh={refreshAll}
        onToast={showToast}
      />
    {/if}

    {#if (status?.pending_transfers?.length ?? 0) > 0}
      {@const prompt = status!.pending_transfers![0]}
      <div class="urgent-bar" role="alert">
        <span class="urgent-text">{middleTruncate(prompt.name, 22)}</span>
        <div class="urgent-actions">
          <button type="button" class="u-btn ok" onclick={() => resolveUrgentTransfer(prompt.transfer_id, true)}>
            Accept
          </button>
          <button type="button" class="u-btn" onclick={() => resolveUrgentTransfer(prompt.transfer_id, false)}>
            Reject
          </button>
        </div>
      </div>
    {/if}

    <UnifiedMediaCard
      target={activeTarget}
      targetLabel={activeDeviceLabel}
      media={activeMedia}
      online={activeOnline}
      onAction={handleMediaAction}
      onVolumeChange={handleVolumeChange}
      onSeek={handleSeek}
      onHandoff={handleHandoff}
    />

    <ClipboardQuickDrop
      items={status?.clipboard_history ?? []}
      {activeTarget}
      targetLabel={activeDeviceLabel}
      {dragHovering}
      onCopyItem={handleCopyClip}
      onSendItem={handleSendClip}
      onPickAndSendFile={handlePickAndSendFile}
    />
  </main>

  <AdvancedDrawer
    open={drawerOpen}
    {status}
    {receivedFiles}
    {popoverShortcut}
    {themeConfig}
    {themeSyncEnabled}
    onClose={() => (drawerOpen = false)}
    onOpenSetupChecklist={reopenSetupChecklist}
    onToggleThemeSync={handleToggleThemeSync}
    onChangeThemeMode={handleChangeThemeMode}
    onSelectThemePreset={handleSelectThemePreset}
    onRefresh={refreshAll}
    onToast={showToast}
  />

  {#if toastText}
    <div class="toast" role="status" aria-live="polite">{toastText}</div>
  {/if}
</div>

<style>
  .popover-shell {
    position: relative;
    width: 100%;
    height: 100%;
    display: flex;
    flex-direction: column;
    border-radius: 22px;
    background: var(--m3-canvas);
    border: 1px solid var(--m3-card-border);
    box-shadow: 0 18px 42px rgba(0, 0, 0, 0.28);
    overflow: hidden;
  }

  .zones {
    flex: 1;
    min-height: 0;
    padding: 8px 14px 14px;
    display: flex;
    flex-direction: column;
    gap: 10px;
    overflow-y: auto;
  }

  .urgent-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 8px 10px;
    border-radius: 12px;
    background: var(--m3-coral-container);
    color: var(--m3-on-coral-container);
    flex-shrink: 0;
  }

  .urgent-text {
    font-size: 11px;
    font-weight: 700;
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
  }

  .urgent-actions {
    display: flex;
    gap: 4px;
    flex-shrink: 0;
  }

  .u-btn {
    border: none;
    height: 24px;
    padding: 0 8px;
    border-radius: 7px;
    background: var(--m3-surface);
    color: var(--m3-ink);
    font-size: 11px;
    font-weight: 700;
    cursor: pointer;
  }

  .u-btn.ok {
    background: var(--m3-primary);
    color: var(--md-sys-color-on-primary);
  }

  .toast {
    position: fixed;
    left: 50%;
    bottom: 14px;
    transform: translateX(-50%) scale(1);
    padding: 7px 14px;
    border-radius: 999px;
    background: var(--md-sys-color-inverse-surface);
    color: var(--md-sys-color-inverse-on-surface);
    font-size: 11px;
    font-weight: 700;
    white-space: nowrap;
    pointer-events: none;
    z-index: 40;
    animation: toast-in var(--motion-fast) var(--ease-out);
  }

  @keyframes toast-in {
    from {
      opacity: 0;
      transform: translateX(-50%) scale(0.95);
    }
    to {
      opacity: 1;
      transform: translateX(-50%) scale(1);
    }
  }
</style>
