<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import QRCode from 'qrcode';
  import { formatKeyMiddle, middleTruncate } from '../lib/format';
  import { THEME_PRESETS, type ThemeConfig, type ThemeMode, type ThemePreset } from '../lib/theme';
  import type {
    BtPairedDevice,
    CameraStatus,
    DoctorReport,
    DynamicLockConfig,
    DynamicLockMode,
    DynamicLockStatus,
    HubStatus,
    MicStatus,
    PairedPeer,
    PendingPairInfo,
    PhoneMountStatus,
    SharedFileEntry,
  } from '../lib/types';

  type DrawerTab = 'network' | 'tools' | 'files';

  let {
    open,
    status,
    receivedFiles,
    popoverShortcut,
    themeConfig,
    themeSyncEnabled,
    onClose,
    onOpenSetupChecklist,
    onToggleThemeSync,
    onChangeThemeMode,
    onSelectThemePreset,
    onRefresh,
    onToast,
  }: {
    open: boolean;
    status: HubStatus | null;
    receivedFiles: SharedFileEntry[];
    popoverShortcut: string;
    themeConfig: ThemeConfig;
    themeSyncEnabled: boolean;
    onClose: () => void;
    onOpenSetupChecklist?: () => void;
    onToggleThemeSync: (enabled: boolean) => void;
    onChangeThemeMode: (mode: ThemeMode) => void;
    onSelectThemePreset: (preset: ThemePreset) => void;
    onRefresh: () => void;
    onToast: (msg: string) => void;
  } = $props();

  let tab = $state<DrawerTab>('network');
  let rescanning = $state(false);
  let pairingTv = $state(false);
  let doctorReport = $state<DoctorReport | null>(null);
  let runningDoctor = $state(false);
  let qrDataUrl = $state('');
  let lastQrUri = '';

  let dynLockConfig = $state<DynamicLockConfig>({
    enabled: false,
    target_mac: null,
    rssi_threshold_dbm: -80,
    grace_period_secs: 30,
    detection_mode: 'hybrid',
  });
  let dynLockStatus = $state<DynamicLockStatus | null>(null);
  let btDevices = $state<BtPairedDevice[]>([]);
  let loadingBt = $state(false);
  let savingDynLock = $state(false);

  function formatLastSeen(ms?: number | null): string {
    if (!ms) return 'Never';
    const diff = Math.max(0, Math.floor((Date.now() - ms) / 1000));
    if (diff < 5) return 'Just now';
    if (diff < 60) return `${diff}s ago`;
    if (diff < 3600) return `${Math.floor(diff / 60)}m ago`;
    return `${Math.floor(diff / 3600)}h ago`;
  }

  async function testDynamicLockNow() {
    try {
      const msg = await invoke<string>('test_dynamic_lock');
      onToast(msg);
    } catch (e) {
      onToast(String(e));
    }
  }

  async function refreshBtDevices() {
    loadingBt = true;
    try {
      btDevices = await invoke<BtPairedDevice[]>('list_paired_bt_devices');
    } catch (e) {
      onToast(String(e));
    } finally {
      loadingBt = false;
    }
  }

  async function refreshDynamicLock() {
    try {
      const [cfg, st] = await Promise.all([
        invoke<DynamicLockConfig>('get_dynamic_lock_config'),
        invoke<DynamicLockStatus>('get_dynamic_lock_status'),
      ]);
      dynLockConfig = cfg;
      dynLockStatus = st;
    } catch {
      // Non-fatal in preview/non-Tauri contexts
    }
  }

  async function saveDynamicLock(next: DynamicLockConfig) {
    savingDynLock = true;
    try {
      dynLockConfig = await invoke<DynamicLockConfig>('set_dynamic_lock_config', {
        config: next,
      });
      dynLockStatus = await invoke<DynamicLockStatus>('get_dynamic_lock_status');
    } catch (e) {
      onToast(String(e));
    } finally {
      savingDynLock = false;
    }
  }

  let webcamStatus = $state<CameraStatus | null>(null);
  let micStatus = $state<MicStatus | null>(null);
  let micBusy = $state(false);
  let webcamRes = $state<'720p' | '1080p'>('720p');
  let webcamFacing = $state<'back' | 'front'>('back');
  let webcamBusy = $state(false);
  let webcamPreviewUrl = $state<string | null>(null);
  let showInlinePreview = $state(false);

  async function refreshWebcamStatus() {
    try {
      const [cam, mic] = await Promise.all([
        invoke<CameraStatus>('get_webcam_status'),
        invoke<MicStatus>('get_mic_status'),
      ]);
      webcamStatus = cam;
      micStatus = mic;
    } catch {
      // Non-fatal in preview/non-Tauri contexts
    }
  }

  async function togglePixelMic() {
    micBusy = true;
    try {
      if (micStatus?.active || micStatus?.state === 'waiting_for_phone') {
        micStatus = await invoke<MicStatus>('stop_continuity_mic');
        onToast('Pixel_Mic stopped');
      } else {
        micStatus = await invoke<MicStatus>('start_continuity_mic');
        onToast('Starting Pixel_Mic (PipeWire)…');
      }
      onRefresh();
    } catch (e) {
      onToast(String(e));
    } finally {
      micBusy = false;
    }
  }

  async function toggleMicMute() {
    try {
      micStatus = await invoke<MicStatus>('set_mic_muted', {
        muted: !(micStatus?.muted ?? false),
      });
    } catch (e) {
      onToast(String(e));
    }
  }

  async function toggleWebcam() {
    webcamBusy = true;
    try {
      if (webcamStatus?.active || webcamStatus?.stream_state === 'waiting_for_phone') {
        webcamStatus = await invoke<CameraStatus>('stop_continuity_camera');
        webcamPreviewUrl = null;
        showInlinePreview = false;
        onToast('Phone webcam stopped');
      } else {
        const w = webcamRes === '1080p' ? 1920 : 1280;
        const h = webcamRes === '1080p' ? 1080 : 720;
        webcamStatus = await invoke<CameraStatus>('start_continuity_camera', {
          facing: webcamFacing,
          width: w,
          height: h,
          fps: 30,
        });
        showInlinePreview = true;
        onToast(
          webcamStatus.v4l2_ready && webcamStatus.v4l2_exclusive_caps
            ? `Streaming to ${webcamStatus.v4l2_device}`
            : 'Waiting for phone — check v4l2loopback command below for Firefox',
        );
      }
      onRefresh();
    } catch (e) {
      onToast(String(e));
    } finally {
      webcamBusy = false;
    }
  }

  async function openWebcamTestPreview() {
    showInlinePreview = true;
    try {
      if (webcamStatus?.preview_running) {
        webcamStatus = await invoke<CameraStatus>('close_webcam_test_preview');
        onToast('Closed ffplay preview (ready for Google Meet)');
      } else if (webcamStatus?.v4l2_ready && webcamStatus?.ffplay_available) {
        const msg = await invoke<string>('open_webcam_test_preview');
        onToast(msg);
        void refreshWebcamStatus();
      } else {
        onToast('Showing inline preview (load v4l2loopback for ffplay/Firefox)');
      }
    } catch (e) {
      onToast(String(e));
    }
  }

  async function copyWebcamText(cmd: string | null | undefined, label: string) {
    if (!cmd) return;
    try {
      await navigator.clipboard.writeText(cmd);
      onToast(`${label} copied`);
    } catch {
      onToast('Copy command manually from box');
    }
  }

  async function flipWebcamLens() {
    try {
      webcamStatus = await invoke<CameraStatus>('switch_camera_lens');
      webcamFacing = webcamStatus.facing === 'front' ? 'front' : 'back';
    } catch (e) {
      onToast(String(e));
    }
  }

  $effect(() => {
    if (!open || tab !== 'tools') return;
    if (!showInlinePreview && !webcamStatus?.active) return;
    let cancelled = false;
    const pollPreview = () => {
      void invoke<string | null>('get_camera_preview')
        .then((url) => {
          if (!cancelled) webcamPreviewUrl = url;
        })
        .catch(() => {});
    };
    pollPreview();
    const timer = setInterval(pollPreview, 250);
    return () => {
      cancelled = true;
      clearInterval(timer);
    };
  });

  $effect(() => {
    if (!open || tab !== 'tools') return;
    void refreshDynamicLock();
    void refreshBtDevices();
    void refreshWebcamStatus();
    const timer = setInterval(() => {
      void invoke<DynamicLockStatus>('get_dynamic_lock_status')
        .then((st) => {
          dynLockStatus = st;
        })
        .catch(() => {});
      void refreshWebcamStatus();
    }, 2000);
    return () => clearInterval(timer);
  });

  $effect(() => {
    if (!open || tab !== 'tools' || !micStatus?.active) return;
    const timer = setInterval(() => {
      void invoke<MicStatus>('get_mic_status')
        .then((m) => {
          micStatus = m;
        })
        .catch(() => {});
    }, 500);
    return () => clearInterval(timer);
  });

  let phoneMount = $state<PhoneMountStatus | null>(null);
  let mountingPhone = $state(false);

  async function refreshPhoneMount() {
    try {
      phoneMount = await invoke<PhoneMountStatus>('get_phone_mount_status');
    } catch {
      // Non-fatal in preview/non-Tauri contexts
    }
  }

  async function openPixelPhotosInGallery() {
    mountingPhone = true;
    try {
      const msg = await invoke<string>('open_pixel_photos_in_gallery');
      onToast(msg);
      void refreshPhoneMount();
    } catch (e) {
      onToast(String(e));
    } finally {
      mountingPhone = false;
    }
  }

  async function mountPhoneInDolphin(subpath = 'Documents') {
    mountingPhone = true;
    try {
      phoneMount = await invoke<PhoneMountStatus>('mount_phone_files_in_dolphin', {
        subpath,
      });
      onToast(`Opened Pixel ${subpath} in Dolphin`);
    } catch (e) {
      onToast(String(e));
    } finally {
      mountingPhone = false;
    }
  }

  async function unmountPhoneFiles() {
    mountingPhone = true;
    try {
      phoneMount = await invoke<PhoneMountStatus>('unmount_phone_files');
      onToast('Phone file share stopped');
    } catch (e) {
      onToast(String(e));
    } finally {
      mountingPhone = false;
    }
  }

  $effect(() => {
    if (!open || tab !== 'files') return;
    void refreshPhoneMount();
    const timer = setInterval(() => {
      void refreshPhoneMount();
    }, 2000);
    return () => clearInterval(timer);
  });

  $effect(() => {
    const uri = status?.pairing_uri ?? '';
    if (!status?.pairing_open || !uri) {
      qrDataUrl = '';
      lastQrUri = '';
      return;
    }
    if (uri === lastQrUri) return;
    lastQrUri = uri;
    QRCode.toDataURL(uri, { width: 120, margin: 1 })
      .then((url) => {
        if (lastQrUri === uri) qrDataUrl = url;
      })
      .catch(() => {});
  });

  function formatBytes(bytes: number): string {
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
    return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  }

  function isConnected(deviceId: string): boolean {
    return status?.connected_peer_ids?.includes(deviceId) ?? false;
  }

  function peerTelemetry(deviceId: string): string {
    const t = status?.peer_telemetry?.find((x) => x.device_id === deviceId);
    if (!t) return '';
    const parts: string[] = [];
    if (t.device_type === 'phone') {
      parts.push(`${t.charging ? '⚡ ' : ''}${t.battery_pct}%`);
    }
    if (typeof t.wifi_rssi === 'number') {
      parts.push(`${t.wifi_rssi} dBm`);
    }
    if (typeof t.storage_free_mb === 'number' && t.storage_free_mb > 0) {
      parts.push(`${(t.storage_free_mb / 1024).toFixed(1)} GB`);
    }
    return parts.join(' · ');
  }

  async function rescanMdns() {
    rescanning = true;
    try {
      const msg = await invoke<string>('rescan_mdns');
      onToast(msg);
      onRefresh();
    } catch (e) {
      onToast(String(e));
    } finally {
      rescanning = false;
    }
  }

  async function togglePairing() {
    try {
      if (status?.pairing_open) {
        await invoke('disable_pairing_mode');
      } else {
        await invoke('enable_pairing_mode');
      }
      onRefresh();
    } catch (e) {
      onToast(String(e));
    }
  }

  async function pairSmartTv() {
    pairingTv = true;
    try {
      const msg = await invoke<string>('pair_smart_tv_adb');
      onToast(msg);
      onRefresh();
    } catch (e) {
      onToast(String(e));
    } finally {
      pairingTv = false;
    }
  }

  async function resolvePair(req: PendingPairInfo, approved: boolean) {
    try {
      await invoke('approve_pending_pair', {
        deviceId: req.device_id,
        approved,
        input: req.default_permissions.input,
        clipboard: req.default_permissions.clipboard,
        files: req.default_permissions.files,
        notifications: req.default_permissions.notifications ?? true,
        filesMode: req.default_permissions.files_mode ?? 'ask',
        screen: req.default_permissions.screen ?? false,
        camera: req.default_permissions.camera ?? false,
        mic: req.default_permissions.mic ?? false,
        audio: req.default_permissions.audio ?? false,
        storage: req.default_permissions.storage ?? false,
        quickActions: req.default_permissions.quick_actions ?? false,
      });
      onToast(approved ? `Paired ${req.device_name}` : `Denied ${req.device_name}`);
      onRefresh();
    } catch (e) {
      onToast(String(e));
    }
  }

  async function togglePerm(
    peer: PairedPeer,
    key: 'input' | 'clipboard' | 'files' | 'notifications',
  ) {
    const next = {
      input: peer.permissions.input,
      clipboard: peer.permissions.clipboard,
      files: peer.permissions.files,
      notifications: peer.permissions.notifications ?? true,
      screen: peer.permissions.screen ?? false,
      camera: peer.permissions.camera ?? false,
      mic: peer.permissions.mic ?? false,
      audio: peer.permissions.audio ?? false,
      storage: peer.permissions.storage ?? false,
      quickActions: peer.permissions.quick_actions ?? false,
    };
    next[key] = !next[key];
    try {
      await invoke('update_peer_permissions', {
        deviceId: peer.device_id,
        ...next,
        filesMode: next.files ? (peer.permissions.files_mode ?? 'ask') : 'deny',
      });
      onRefresh();
    } catch (e) {
      onToast(String(e));
    }
  }

  async function revokePeer(peer: PairedPeer) {
    try {
      await invoke('revoke_peer', { deviceId: peer.device_id });
      onToast(`Revoked ${peer.device_name}`);
      onRefresh();
    } catch (e) {
      onToast(String(e));
    }
  }

  async function toggleAutostart() {
    const next = !(status?.autostart_enabled ?? false);
    try {
      await invoke('set_autostart_enabled', { enabled: next });
      onRefresh();
    } catch (e) {
      onToast(String(e));
    }
  }

  async function runDoctor() {
    runningDoctor = true;
    try {
      doctorReport = await invoke<DoctorReport>('run_ecosystem_doctor');
    } catch (e) {
      onToast(String(e));
    } finally {
      runningDoctor = false;
    }
  }

  async function resolveTransfer(transferId: string, approved: boolean) {
    try {
      await invoke('resolve_transfer_prompt', { transferId, approved });
      onRefresh();
    } catch (e) {
      onToast(String(e));
    }
  }

  async function clearFinished() {
    try {
      await invoke('clear_finished_transfers');
      onRefresh();
    } catch (e) {
      onToast(String(e));
    }
  }

  async function runTool(cmd: string, args: Record<string, unknown> = {}, okMsg?: string) {
    try {
      await invoke(cmd, args);
      if (okMsg) onToast(okMsg);
      onRefresh();
    } catch (e) {
      onToast(String(e));
    }
  }

  async function sendTvKey(key: string) {
    await runTool('send_device_key', { target: 'tv', key, longPress: false });
  }
</script>

<div
  class="drawer-backdrop"
  class:open
  aria-hidden={!open}
  onclick={onClose}
  role="presentation"
></div>

<aside
  class="drawer"
  class:open
  aria-label="Network & Security"
  aria-hidden={!open}
>
  <div class="drawer-head">
    <h2>Network &amp; Security</h2>
    <button type="button" class="close-btn" onclick={onClose} aria-label="Close drawer">
      <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round">
        <path d="M18 6L6 18M6 6l12 12" />
      </svg>
    </button>
  </div>

  <div class="drawer-tabs" role="tablist">
    <button type="button" role="tab" aria-selected={tab === 'network'} class="dtab" class:active={tab === 'network'} onclick={() => (tab = 'network')}>
      Network
    </button>
    <button type="button" role="tab" aria-selected={tab === 'tools'} class="dtab" class:active={tab === 'tools'} onclick={() => (tab = 'tools')}>
      Tools
    </button>
    <button type="button" role="tab" aria-selected={tab === 'files'} class="dtab" class:active={tab === 'files'} onclick={() => (tab = 'files')}>
      Files
      {#if (status?.pending_transfers?.length ?? 0) > 0}
        <span class="tab-count">{status?.pending_transfers?.length}</span>
      {/if}
    </button>
  </div>

  <div class="drawer-body">
    {#if tab === 'network'}
      <div class="section-card">
        <div class="row-between">
          <span class="label">Ed25519 Identity</span>
          <span class="mono">{formatKeyMiddle(status?.fingerprint, 18)}</span>
        </div>
        <div class="row-between">
          <span class="label">LAN Endpoint</span>
          <span class="mono">{status ? `${status.ip}:${status.ws_port}` : '—'}</span>
        </div>
        <div class="row-between">
          <span class="label">Toggle Shortcut</span>
          <span class="mono">{popoverShortcut}</span>
        </div>
        <div class="btn-row">
          <button type="button" class="btn-soft" onclick={rescanMdns} disabled={rescanning}>
            {rescanning ? 'Scanning…' : 'Rescan mDNS'}
          </button>
          <button type="button" class="btn-primary" onclick={togglePairing}>
            {status?.pairing_open ? 'Close Pairing' : 'Pair Device'}
          </button>
        </div>
        <button type="button" class="btn-soft" style="width:100%;" onclick={pairSmartTv} disabled={pairingTv}>
          {pairingTv ? 'Pairing Smart TV…' : 'Pair Smart TV (1-Click ADB)'}
        </button>
        {#if onOpenSetupChecklist}
          <button type="button" class="btn-soft" style="width:100%;" onclick={onOpenSetupChecklist}>
            Setup Checklist
          </button>
        {/if}
      </div>

      {#if (status?.pending_pairs?.length ?? 0) > 0}
        {#each status!.pending_pairs as req (req.device_id)}
          <div class="section-card highlight">
            <div class="card-heading">Pairing request: {req.device_name}</div>
            <div class="mono-small">FP {formatKeyMiddle(req.fingerprint, 20)}</div>
            <div class="btn-row">
              <button type="button" class="btn-primary" onclick={() => resolvePair(req, true)}>Approve</button>
              <button type="button" class="btn-soft" onclick={() => resolvePair(req, false)}>Deny</button>
            </div>
          </div>
        {/each}
      {/if}

      {#if status?.pairing_open}
        <div class="section-card pairing-box">
          <div class="pair-pin">{status.pairing_pin}</div>
          <div class="mono-small">Expires in {status.pairing_remaining_secs}s</div>
          {#if qrDataUrl}
            <img src={qrDataUrl} alt="Pairing QR code" width="112" height="112" class="qr-img" />
          {/if}
        </div>
      {/if}

      <div class="section-card">
        <div class="row-between">
          <span class="card-heading">Material 3 Theme Sync</span>
          <button
            type="button"
            role="switch"
            aria-checked={themeSyncEnabled}
            aria-label="Toggle Material 3 Theme Sync"
            class="switch"
            class:on={themeSyncEnabled}
            onclick={() => onToggleThemeSync(!themeSyncEnabled)}
          >
            <span class="thumb"></span>
          </button>
        </div>
        <div class="seg-row">
          {#each ['system', 'light', 'dark'] as mode}
            <button
              type="button"
              class="seg-btn"
              class:active={themeConfig.mode === mode}
              onclick={() => onChangeThemeMode(mode as ThemeMode)}
            >
              {mode === 'system' ? 'Auto' : mode === 'light' ? 'Light' : 'Dark'}
            </button>
          {/each}
        </div>
        <div class="swatch-row">
          {#each THEME_PRESETS as preset (preset.id)}
            <button
              type="button"
              class="swatch"
              class:active={themeConfig.presetId === preset.id}
              style={`background:${preset.hex};`}
              title={preset.name}
              aria-label={preset.name}
              onclick={() => onSelectThemePreset(preset)}
            ></button>
          {/each}
        </div>
        <div class="row-between" style="margin-top: 4px;">
          <span class="label">Launch on login</span>
          <button
            type="button"
            role="switch"
            aria-checked={Boolean(status?.autostart_enabled)}
            aria-label="Launch on login"
            class="switch"
            class:on={Boolean(status?.autostart_enabled)}
            onclick={toggleAutostart}
          >
            <span class="thumb"></span>
          </button>
        </div>
      </div>

      <div class="section-card">
        <div class="card-heading">Paired Peers ({status?.paired_peers?.length ?? 0})</div>
        {#if (status?.paired_peers?.length ?? 0) === 0}
          <div class="muted-note">No paired devices yet.</div>
        {:else}
          {#each status!.paired_peers as peer (peer.device_id)}
            <div class="peer-item">
              <div class="row-between">
                <div class="peer-name-row">
                  <span class="peer-dot" class:on={isConnected(peer.device_id)}></span>
                  <strong>{peer.device_name}</strong>
                </div>
                <button type="button" class="text-danger" onclick={() => revokePeer(peer)}>Revoke</button>
              </div>
              <div class="mono-small">
                {formatKeyMiddle(peer.fingerprint, 18)}{peerTelemetry(peer.device_id) ? ` · ${peerTelemetry(peer.device_id)}` : ''}
              </div>
              <div class="perm-chips">
                <button type="button" class="perm-chip" class:on={peer.permissions.input} onclick={() => togglePerm(peer, 'input')}>Input</button>
                <button type="button" class="perm-chip" class:on={peer.permissions.clipboard} onclick={() => togglePerm(peer, 'clipboard')}>Clip</button>
                <button type="button" class="perm-chip" class:on={peer.permissions.files} onclick={() => togglePerm(peer, 'files')}>Files</button>
                <button type="button" class="perm-chip" class:on={peer.permissions.notifications ?? true} onclick={() => togglePerm(peer, 'notifications')}>Notif</button>
              </div>
            </div>
          {/each}
        {/if}
      </div>

      <div class="section-card">
        <div class="row-between">
          <span class="card-heading">Diagnostics</span>
          <button type="button" class="btn-soft" onclick={runDoctor} disabled={runningDoctor}>
            {runningDoctor ? 'Running…' : 'Run Doctor'}
          </button>
        </div>
        {#if doctorReport}
          <div class="mono-small">{doctorReport.healthy_count}/{doctorReport.total_count} healthy</div>
          <div class="doc-list">
            {#each doctorReport.checks as chk (chk.id)}
              <div class="doc-row">
                <span class="doc-badge" class:ok={chk.status === 'ok'}>{chk.status}</span>
                <span class="doc-name">{chk.name}</span>
              </div>
            {/each}
          </div>
        {/if}
      </div>
    {:else if tab === 'tools'}
      <div class="section-card">
        <div class="card-heading">Quick Actions</div>
        <div class="btn-grid">
          <button type="button" class="btn-soft" onclick={() => runTool('ring_device', { target: 'phone', action: 'ring' }, 'Ringing Pixel 9')}>
            Ring Phone
          </button>
          <button type="button" class="btn-soft" onclick={() => runTool('toggle_tv_mouse_overlay')}>
            TV Mouse (Ctrl+Shift+M)
          </button>
          <button type="button" class="btn-soft" onclick={() => runTool('toggle_desktop_widget')}>
            Desktop Widget
          </button>
          <button type="button" class="btn-soft" onclick={() => runTool('open_received_folder')}>
            Received Folder
          </button>
        </div>
      </div>

      <div class="section-card">
        <div class="row-between">
          <div class="peer-name-row">
            <span
              class="peer-dot"
              class:on={Boolean(dynLockStatus?.enabled && (dynLockStatus?.connected || dynLockStatus?.lan_alive || dynLockStatus?.bt_seen))}
              class:warn={Boolean(dynLockStatus?.state === 'countdown')}
            ></span>
            <span class="card-heading">Dynamic Lock</span>
          </div>
          <button
            type="button"
            role="switch"
            aria-checked={dynLockConfig.enabled}
            aria-label="Toggle Dynamic Lock"
            class="switch"
            class:on={dynLockConfig.enabled}
            disabled={savingDynLock || (dynLockConfig.detection_mode === 'bluetooth' && dynLockStatus?.bt_available === false)}
            onclick={() => saveDynamicLock({ ...dynLockConfig, enabled: !dynLockConfig.enabled })}
          >
            <span class="thumb"></span>
          </button>
        </div>

        <div class="seg-row" role="radiogroup" aria-label="Detection mode">
          {#each [
            { id: 'hybrid', label: 'Hybrid' },
            { id: 'lan_heartbeat', label: 'LAN' },
            { id: 'bluetooth', label: 'Bluetooth' },
          ] as m (m.id)}
            <button
              type="button"
              class="seg-btn"
              class:active={dynLockConfig.detection_mode === m.id}
              disabled={savingDynLock}
              onclick={() => void saveDynamicLock({ ...dynLockConfig, detection_mode: m.id as DynamicLockMode })}
            >
              {m.label}
            </button>
          {/each}
        </div>

        {#if dynLockConfig.detection_mode !== 'lan_heartbeat'}
          <div class="dyn-select-row">
            <select
              class="dyn-select"
              aria-label="Paired Bluetooth phone"
              value={dynLockConfig.target_mac ?? ''}
              disabled={savingDynLock || btDevices.length === 0}
              onchange={(e) => {
                const val = (e.currentTarget as HTMLSelectElement).value;
                void saveDynamicLock({
                  ...dynLockConfig,
                  target_mac: val ? val : null,
                });
              }}
            >
              <option value="">{btDevices.length === 0 ? 'No paired BT devices' : 'Select paired phone…'}</option>
              {#each btDevices as dev (dev.mac)}
                <option value={dev.mac}>
                  {dev.name} ({dev.mac}){dev.connected ? ' •' : ''}
                </option>
              {/each}
            </select>
            <button
              type="button"
              class="btn-soft dyn-refresh"
              onclick={refreshBtDevices}
              disabled={loadingBt}
              aria-label="Refresh Bluetooth devices"
            >
              {loadingBt ? '…' : 'Refresh'}
            </button>
          </div>
        {/if}

        <label class="dyn-slider">
          <div class="row-between">
            <span class="label">Grace period</span>
            <span class="mono">{dynLockConfig.grace_period_secs}s</span>
          </div>
          <input
            type="range"
            min="5"
            max="120"
            step="5"
            value={dynLockConfig.grace_period_secs}
            oninput={(e) => {
              dynLockConfig = {
                ...dynLockConfig,
                grace_period_secs: Number((e.currentTarget as HTMLInputElement).value),
              };
            }}
            onchange={() => void saveDynamicLock(dynLockConfig)}
          />
        </label>

        {#if dynLockConfig.detection_mode !== 'lan_heartbeat'}
          <label class="dyn-slider">
            <div class="row-between">
              <span class="label">Signal threshold</span>
              <span class="mono">{dynLockConfig.rssi_threshold_dbm} dBm</span>
            </div>
            <input
              type="range"
              min="-95"
              max="-55"
              step="5"
              value={dynLockConfig.rssi_threshold_dbm}
              oninput={(e) => {
                dynLockConfig = {
                  ...dynLockConfig,
                  rssi_threshold_dbm: Number((e.currentTarget as HTMLInputElement).value),
                };
              }}
              onchange={() => void saveDynamicLock(dynLockConfig)}
            />
          </label>
        {/if}

        <div class="dyn-diag-grid">
          <span class="dyn-pill" class:ok={Boolean(dynLockStatus?.bt_paired)}>
            Paired: {dynLockStatus?.bt_paired ? 'Yes' : 'No'}
          </span>
          <span class="dyn-pill" class:ok={Boolean(dynLockStatus?.bt_seen)}>
            Seen: {dynLockStatus?.bt_seen ? 'Yes' : 'No'}
          </span>
          <span class="dyn-pill" class:ok={dynLockStatus?.rssi_dbm !== null && dynLockStatus?.rssi_dbm !== undefined}>
            RSSI: {dynLockStatus?.rssi_dbm !== null && dynLockStatus?.rssi_dbm !== undefined ? `${dynLockStatus.rssi_dbm} dBm` : '—'}
          </span>
          <span class="dyn-pill" class:ok={Boolean(dynLockStatus?.lan_alive)}>
            LAN: {dynLockStatus?.lan_alive ? 'Alive' : 'Offline'}
          </span>
          <span class="dyn-pill">
            Last: {formatLastSeen(dynLockStatus?.last_seen_ms)}
          </span>
        </div>

        <div class="row-between">
          <span class="mono-small dyn-detail">
            {dynLockStatus?.detail ?? 'Off'}
            {#if dynLockStatus?.diagnostic_note}
              · {dynLockStatus.diagnostic_note}
            {/if}
          </span>
          <button
            type="button"
            class="btn-soft dyn-refresh"
            onclick={testDynamicLockNow}
          >
            Test Lock
          </button>
        </div>
      </div>

      <div class="section-card">
        <div class="row-between">
          <div class="peer-name-row">
            <span
              class="peer-dot"
              class:on={Boolean(webcamStatus?.stream_state === 'receiving' || (webcamStatus?.v4l2_ready && webcamStatus?.v4l2_exclusive_caps))}
              class:warn={Boolean(webcamStatus?.stream_state === 'waiting_for_phone' || webcamStatus?.stream_state === 'error')}
            ></span>
            <span class="card-heading">Pixel Webcam</span>
          </div>
          <span class="state-tag">
            {#if webcamStatus?.stream_state === 'error'}
              Error
            {:else if webcamStatus?.stream_state === 'receiving'}
              {(webcamStatus.fps_actual ?? 0) > 0
                ? `${webcamStatus.fps_actual!.toFixed(1)} fps`
                : 'Live'}
            {:else if webcamStatus?.stream_state === 'waiting_for_phone'}
              Waiting
            {:else if webcamStatus?.v4l2_ready && webcamStatus?.v4l2_exclusive_caps}
              Ready
            {:else}
              Setup
            {/if}
          </span>
        </div>

        <div class="mono-small dyn-detail">
          {#if webcamStatus?.stream_state === 'error' && webcamStatus?.last_error}
            Error: {webcamStatus.last_error}
          {:else if webcamStatus?.stream_state === 'receiving'}
            Receiving {(webcamStatus.fps_actual ?? 0).toFixed(1)} fps · {webcamStatus.frames_received} frames
            {#if webcamStatus.v4l2_device}
              · {webcamStatus.v4l2_card_label ?? 'Pixel Webcam'} ({webcamStatus.v4l2_device})
            {/if}
          {:else if webcamStatus?.stream_state === 'waiting_for_phone'}
            Waiting for phone camera stream…
          {:else if webcamStatus?.lan_port_reachable === false}
            LAN port 8900 unreachable — check hub/firewall
          {:else if webcamStatus?.v4l2_ready && webcamStatus?.v4l2_device}
            {webcamStatus.v4l2_card_label ?? 'Pixel Webcam'} ({webcamStatus.v4l2_device}) · {webcamStatus.width ?? 1280}×{webcamStatus.height ?? 720}
            {webcamStatus.v4l2_exclusive_caps ? ' · Firefox ready' : ' · needs exclusive_caps=1'}
            {webcamStatus.pipewire_camera_visible ? ' · PipeWire visible' : ''}
          {:else}
            v4l2loopback not loaded
          {/if}
        </div>

        {#if webcamStatus?.preview_running}
          <div class="mono-small dyn-detail setup-cmd">
            Close ffplay preview before joining Google Meet so Firefox can open {webcamStatus.v4l2_device ?? 'Pixel Webcam'}.
          </div>
        {/if}

        {#if showInlinePreview && webcamPreviewUrl}
          <img src={webcamPreviewUrl} alt="Phone webcam preview" class="webcam-preview" />
        {/if}

        <div class="seg-row two-col">
          <button
            type="button"
            class="seg-btn"
            class:active={webcamRes === '720p'}
            onclick={() => (webcamRes = '720p')}
          >
            720p30
          </button>
          <button
            type="button"
            class="seg-btn"
            class:active={webcamRes === '1080p'}
            onclick={() => (webcamRes = '1080p')}
          >
            1080p30
          </button>
        </div>

        <div class="seg-row two-col">
          <button
            type="button"
            class="seg-btn"
            class:active={webcamFacing === 'back'}
            onclick={() => (webcamFacing = 'back')}
          >
            Back lens
          </button>
          <button
            type="button"
            class="seg-btn"
            class:active={webcamFacing === 'front'}
            onclick={() => (webcamFacing = 'front')}
          >
            Front lens
          </button>
        </div>

        <div class="btn-row">
          <button
            type="button"
            class="btn-primary"
            onclick={toggleWebcam}
            disabled={webcamBusy}
          >
            {webcamStatus?.active || webcamStatus?.stream_state === 'waiting_for_phone'
              ? 'Stop Webcam'
              : 'Start Webcam'}
          </button>
          <button
            type="button"
            class="btn-soft"
            onclick={openWebcamTestPreview}
            disabled={webcamBusy}
          >
            {webcamStatus?.preview_running ? 'Close Preview' : 'Test Preview'}
          </button>
        </div>

        {#if webcamStatus?.active}
          <button
            type="button"
            class="btn-soft"
            style="width:100%;"
            onclick={flipWebcamLens}
            disabled={webcamBusy}
          >
            Flip Lens ({webcamFacing === 'front' ? 'Front' : 'Back'})
          </button>
        {/if}

        {#if webcamStatus?.setup_hint && (!webcamStatus.v4l2_ready || !webcamStatus.v4l2_exclusive_caps)}
          <div class="setup-box">
            <div class="mono-small dyn-detail setup-cmd">{webcamStatus.setup_hint}</div>
            <div class="row-between">
              <span class="mono-small dyn-detail">After loading, restart Firefox for Google Meet.</span>
              <button type="button" class="btn-soft setup-copy" onclick={() => copyWebcamText(webcamStatus?.setup_hint, 'Setup command')}>
                Copy
              </button>
            </div>
          </div>
        {/if}

        {#if webcamStatus?.persist_hint}
          <div class="setup-box">
            <div class="row-between">
              <span class="mono-small dyn-detail">Persist across reboots (/etc/modules-load.d + modprobe.d):</span>
              <button type="button" class="btn-soft setup-copy" onclick={() => copyWebcamText(webcamStatus?.persist_hint, 'Persist command')}>
                Copy
              </button>
            </div>
          </div>
        {/if}

        <div class="mic-divider"></div>

        <div class="row-between">
          <div class="peer-name-row">
            <span
              class="peer-dot"
              class:on={Boolean(micStatus?.state === 'streaming')}
              class:warn={Boolean(micStatus?.state === 'waiting_for_phone' || micStatus?.state === 'muted' || micStatus?.state === 'error')}
            ></span>
            <span class="card-heading">Pixel_Mic</span>
          </div>
          <span class="state-tag">
            {#if micStatus?.state === 'error'}
              Error
            {:else if micStatus?.state === 'muted'}
              Muted
            {:else if micStatus?.state === 'streaming'}
              Streaming
            {:else if micStatus?.state === 'waiting_for_phone'}
              Waiting
            {:else}
              Off
            {/if}
          </span>
        </div>

        <div class="mic-meter-track" aria-label="Pixel_Mic level">
          <div
            class="mic-meter-fill"
            style={`transform: scaleX(${((micStatus?.level_pct ?? 0) / 100).toFixed(2)});`}
          ></div>
        </div>

        {#if micStatus?.last_error}
          <div class="mono-small dyn-detail">Error: {micStatus.last_error}</div>
        {:else}
          <div class="mono-small dyn-detail">
            PipeWire source: {micStatus?.source_label ?? 'Pixel_Mic'}
            {micStatus?.source_visible ? ' · Active in Google Meet' : ' · Select in Meet → Microphone'}
          </div>
        {/if}

        <div class="btn-row">
          <button
            type="button"
            class="btn-primary"
            onclick={togglePixelMic}
            disabled={micBusy}
          >
            {micStatus?.active || micStatus?.state === 'waiting_for_phone'
              ? 'Stop Mic'
              : 'Start Mic'}
          </button>
          <button
            type="button"
            class="btn-soft"
            onclick={toggleMicMute}
            disabled={micBusy || !micStatus?.active}
          >
            {micStatus?.muted ? 'Unmute' : 'Mute'}
          </button>
        </div>
      </div>

      <div class="section-card">
        <div class="card-heading">Smart TV D-Pad</div>
        <div class="dpad">
          <button type="button" class="btn-soft" onclick={() => sendTvKey('Back')}>Back</button>
          <button type="button" class="btn-soft" onclick={() => sendTvKey('DpadUp')}>↑</button>
          <button type="button" class="btn-soft" onclick={() => sendTvKey('Home')}>Home</button>
          <button type="button" class="btn-soft" onclick={() => sendTvKey('DpadLeft')}>←</button>
          <button type="button" class="btn-primary" onclick={() => sendTvKey('DpadCenter')}>OK</button>
          <button type="button" class="btn-soft" onclick={() => sendTvKey('DpadRight')}>→</button>
          <span></span>
          <button type="button" class="btn-soft" onclick={() => sendTvKey('DpadDown')}>↓</button>
          <span></span>
        </div>
      </div>

      <div class="section-card">
        <div class="card-heading">Continuity Streams</div>
        <div class="btn-grid">
          <button
            type="button"
            class="btn-soft"
            onclick={() =>
              runTool(
                status?.audio_sink?.active ? 'stop_audio_sink' : 'start_audio_sink',
                status?.audio_sink?.active ? {} : { target: 'phone' },
              )}
          >
            Audio: {status?.audio_sink?.active ? 'On' : 'Off'}
          </button>
          <button
            type="button"
            class="btn-soft"
            onclick={() =>
              runTool(
                status?.mic?.active ? 'stop_continuity_mic' : 'start_continuity_mic',
              )}
          >
            Mic: {status?.mic?.active ? 'On' : 'Off'}
          </button>
        </div>
      </div>
    {:else}
      <div class="section-card">
        <div class="row-between">
          <div class="peer-name-row">
            <span
              class="peer-dot"
              class:on={Boolean(phoneMount?.mounted || phoneMount?.phone_sharing)}
            ></span>
            <span class="card-heading">Pixel Photos &amp; Files</span>
          </div>
          <span class="state-tag">
            {phoneMount?.phone_sharing
              ? 'Ready'
              : phoneMount?.mounted
                ? 'Mounted'
                : 'Gallery'}
          </span>
        </div>
        <div class="mono-small dyn-detail">
          {phoneMount?.phone_sharing
            ? 'Browse Pixel photos natively in Ecosystem Gallery'
            : (phoneMount?.detail ?? 'Open Pixel Photos in Gallery or Documents in Dolphin')}
        </div>
        {#if phoneMount?.all_files_granted === false}
          <div class="mono-small dyn-detail">
            Enable All Files Access on Pixel to see every folder.
          </div>
        {/if}
        <button
          type="button"
          class="btn-primary"
          style="width:100%;"
          onclick={openPixelPhotosInGallery}
          disabled={mountingPhone}
        >
          {mountingPhone ? 'Opening…' : 'Open Pixel Photos'}
        </button>
        <div class="btn-row">
          <button
            type="button"
            class="btn-soft"
            onclick={() => mountPhoneInDolphin('Documents')}
            disabled={mountingPhone}
          >
            Documents (Dolphin)
          </button>
          <button
            type="button"
            class="btn-soft"
            onclick={unmountPhoneFiles}
            disabled={mountingPhone || !(phoneMount?.mounted || phoneMount?.phone_sharing)}
          >
            Unmount
          </button>
        </div>
      </div>

      {#if (status?.pending_transfers?.length ?? 0) > 0}
        {#each status!.pending_transfers! as p (p.transfer_id)}
          <div class="section-card highlight">
            <div class="card-heading">Incoming: {middleTruncate(p.name, 26)}</div>
            <div class="mono-small">{formatBytes(p.size)}</div>
            <div class="btn-row">
              <button type="button" class="btn-primary" onclick={() => resolveTransfer(p.transfer_id, true)}>Accept</button>
              <button type="button" class="btn-soft" onclick={() => resolveTransfer(p.transfer_id, false)}>Reject</button>
            </div>
          </div>
        {/each}
      {/if}

      <div class="section-card">
        <div class="row-between">
          <span class="card-heading">Transfers ({status?.active_transfers?.length ?? 0})</span>
          <button type="button" class="btn-soft" onclick={clearFinished}>Clear</button>
        </div>
        {#if (status?.active_transfers?.length ?? 0) === 0}
          <div class="muted-note">No active or recent transfers.</div>
        {:else}
          {#each status!.active_transfers! as t (t.transfer_id)}
            <div class="transfer-row">
              <div class="row-between">
                <span class="file-name">{middleTruncate(t.name, 26)}</span>
                <span class="state-tag">{t.state}</span>
              </div>
              <div class="mono-small">
                {formatBytes(t.bytes_transferred)} / {formatBytes(t.size)}
              </div>
            </div>
          {/each}
        {/if}
      </div>

      <div class="section-card">
        <div class="row-between">
          <span class="card-heading">Received ({receivedFiles.length})</span>
          <button type="button" class="btn-soft" onclick={() => runTool('open_received_folder')}>Open</button>
        </div>
        {#if receivedFiles.length === 0}
          <div class="muted-note">No received files yet.</div>
        {:else}
          {#each receivedFiles.slice(0, 8) as f (f.path)}
            <div class="row-between">
              <span class="file-name">{middleTruncate(f.name, 26)}</span>
              <span class="mono-small">{formatBytes(f.size_bytes)}</span>
            </div>
          {/each}
        {/if}
      </div>
    {/if}
  </div>
</aside>

<style>
  .drawer-backdrop {
    position: fixed;
    inset: 0;
    background: rgba(0, 0, 0, 0.34);
    opacity: 0;
    pointer-events: none;
    transition: opacity 180ms var(--ease-out);
    z-index: 20;
    border-radius: 22px;
  }

  .drawer-backdrop.open {
    opacity: 1;
    pointer-events: auto;
  }

  .drawer {
    position: fixed;
    top: 0;
    right: 0;
    bottom: 0;
    width: min(332px, 90%);
    background: var(--m3-canvas);
    border-left: 1px solid var(--m3-card-border);
    border-radius: 22px 22px 22px 22px;
    display: flex;
    flex-direction: column;
    transform: translateX(102%);
    opacity: 0.96;
    transition: transform var(--motion-drawer) var(--ease-out), opacity var(--motion-drawer) var(--ease-out);
    z-index: 25;
    box-shadow: -8px 0 28px rgba(0, 0, 0, 0.22);
    overflow: hidden;
  }

  .drawer.open {
    transform: translateX(0);
    opacity: 1;
  }

  .drawer-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 14px 14px 8px;
    flex-shrink: 0;
  }

  .drawer-head h2 {
    margin: 0;
    font-size: 14px;
    font-weight: 800;
    color: var(--m3-ink);
  }

  .close-btn {
    width: 28px;
    height: 28px;
    border: none;
    border-radius: 8px;
    background: transparent;
    color: var(--m3-ink-muted);
    display: grid;
    place-items: center;
    cursor: pointer;
  }

  .close-btn:hover {
    background: var(--md-sys-color-surface-container-high);
    color: var(--m3-ink);
  }

  .drawer-tabs {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 4px;
    margin: 0 14px 10px;
    padding: 3px;
    border-radius: 11px;
    background: var(--md-sys-color-surface-container);
    flex-shrink: 0;
  }

  .dtab {
    border: none;
    border-radius: 8px;
    height: 28px;
    background: transparent;
    color: var(--m3-ink-muted);
    font-size: 11px;
    font-weight: 700;
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 4px;
  }

  .dtab.active {
    background: var(--m3-surface);
    color: var(--m3-ink);
  }

  .tab-count {
    background: var(--m3-coral);
    color: var(--md-sys-color-on-tertiary);
    border-radius: 999px;
    padding: 0 5px;
    font-size: 10px;
    font-variant-numeric: tabular-nums;
  }

  .drawer-body {
    flex: 1;
    overflow-y: auto;
    padding: 0 14px 14px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .section-card {
    padding: 11px 12px;
    border-radius: 14px;
    background: var(--m3-surface);
    border: 1px solid var(--m3-card-border);
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .section-card.highlight {
    background: var(--m3-coral-container);
    color: var(--m3-on-coral-container);
  }

  .pairing-box {
    align-items: center;
    text-align: center;
  }

  .pair-pin {
    font-size: 24px;
    font-weight: 900;
    letter-spacing: 0.14em;
    font-variant-numeric: tabular-nums;
    color: var(--m3-primary);
  }

  .qr-img {
    border-radius: 10px;
    background: #ffffff;
    padding: 4px;
  }

  .row-between {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .card-heading {
    font-size: 12px;
    font-weight: 800;
    color: var(--m3-ink);
  }

  .label {
    font-size: 11px;
    font-weight: 600;
    color: var(--m3-ink-muted);
  }

  .mono,
  .mono-small {
    font-family: ui-monospace, 'JetBrains Mono', monospace;
    font-size: 11px;
    color: var(--m3-ink);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .mono-small {
    font-size: 10px;
    color: var(--m3-ink-muted);
  }

  .btn-row,
  .btn-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 6px;
  }

  .btn-soft,
  .btn-primary {
    height: 30px;
    padding: 0 10px;
    border: none;
    border-radius: 9px;
    font-size: 11px;
    font-weight: 700;
    cursor: pointer;
    white-space: nowrap;
  }

  .btn-soft {
    background: var(--md-sys-color-surface-container-high);
    color: var(--m3-ink);
  }

  .btn-primary {
    background: var(--m3-primary);
    color: var(--md-sys-color-on-primary);
  }

  .btn-soft:disabled {
    opacity: 0.5;
    cursor: not-allowed;
  }

  .switch {
    position: relative;
    width: 38px;
    height: 22px;
    border: none;
    border-radius: 999px;
    background: var(--md-sys-color-outline-variant);
    padding: 2px;
    cursor: pointer;
    flex-shrink: 0;
  }

  .switch.on {
    background: var(--m3-primary);
  }

  .thumb {
    display: block;
    width: 18px;
    height: 18px;
    border-radius: 999px;
    background: #ffffff;
    transform: translateX(0);
    transition: transform var(--motion-fast) var(--ease-out);
  }

  .switch.on .thumb {
    transform: translateX(16px);
  }

  .seg-row {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 4px;
    background: var(--md-sys-color-surface-container);
    padding: 3px;
    border-radius: 9px;
  }

  .seg-btn {
    border: none;
    height: 24px;
    border-radius: 6px;
    background: transparent;
    color: var(--m3-ink-muted);
    font-size: 11px;
    font-weight: 700;
    cursor: pointer;
  }

  .seg-btn.active {
    background: var(--m3-surface);
    color: var(--m3-ink);
  }

  .swatch-row {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .swatch {
    width: 18px;
    height: 18px;
    border-radius: 999px;
    border: 2px solid transparent;
    padding: 0;
    cursor: pointer;
  }

  .swatch.active {
    transform: scale(1.12);
    border-color: var(--m3-ink);
  }

  .peer-item {
    display: flex;
    flex-direction: column;
    gap: 5px;
    padding-top: 6px;
    border-top: 1px solid var(--m3-card-border);
  }

  .peer-name-row {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
  }

  .peer-dot {
    width: 6px;
    height: 6px;
    border-radius: 999px;
    background: var(--status-discovering);
  }

  .peer-dot.on {
    background: var(--status-connected);
  }

  .peer-dot.warn {
    background: var(--m3-coral);
  }

  .dyn-select-row {
    display: flex;
    gap: 6px;
    align-items: center;
  }

  .dyn-select {
    flex: 1;
    min-width: 0;
    height: 30px;
    padding: 0 8px;
    border-radius: 9px;
    border: 1px solid var(--m3-card-border);
    background: var(--md-sys-color-surface-container);
    color: var(--m3-ink);
    font-size: 11px;
    font-weight: 600;
  }

  .dyn-refresh {
    flex-shrink: 0;
    padding: 0 9px;
  }

  .dyn-slider {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .dyn-slider input[type='range'] {
    width: 100%;
    height: 16px;
    margin: 0;
    accent-color: var(--m3-primary);
    cursor: pointer;
  }

  .dyn-detail {
    white-space: normal;
    line-height: 1.25;
  }

  .dyn-diag-grid {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }

  .dyn-pill {
    font-size: 9.5px;
    font-weight: 700;
    font-variant-numeric: tabular-nums;
    padding: 2px 6px;
    border-radius: 6px;
    background: var(--md-sys-color-surface-container);
    color: var(--m3-ink-muted);
    white-space: nowrap;
  }

  .dyn-pill.ok {
    background: var(--m3-teal-container);
    color: var(--m3-on-teal-container);
  }

  .seg-row.two-col {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }

  .setup-box {
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .setup-cmd {
    user-select: text;
    word-break: break-word;
    padding: 5px 7px;
    border-radius: 7px;
    background: var(--md-sys-color-surface-container);
  }

  .setup-copy {
    height: 24px;
    padding: 0 8px;
    font-size: 10px;
    flex-shrink: 0;
  }

  .webcam-preview {
    width: 100%;
    max-height: 150px;
    object-fit: cover;
    border-radius: 10px;
    background: #0d1014;
    border: 1px solid var(--m3-card-border);
  }

  .mic-divider {
    height: 1px;
    background: var(--m3-card-border);
    margin: 2px 0;
  }

  .mic-meter-track {
    width: 100%;
    height: 6px;
    border-radius: 999px;
    background: var(--md-sys-color-surface-container);
    overflow: hidden;
  }

  .mic-meter-fill {
    width: 100%;
    height: 100%;
    border-radius: 999px;
    background: var(--m3-primary);
    transform-origin: left center;
    transition: transform 90ms var(--ease-out);
  }

  .text-danger {
    border: none;
    background: transparent;
    color: var(--md-sys-color-error);
    font-size: 10px;
    font-weight: 700;
    cursor: pointer;
    padding: 2px 4px;
  }

  .perm-chips {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }

  .perm-chip {
    border: none;
    border-radius: 6px;
    padding: 3px 7px;
    font-size: 10px;
    font-weight: 700;
    background: var(--md-sys-color-surface-container);
    color: var(--m3-ink-muted);
    cursor: pointer;
  }

  .perm-chip.on {
    background: var(--m3-primary-container);
    color: var(--m3-on-primary-container);
  }

  .doc-list {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .doc-row {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 11px;
  }

  .doc-badge {
    text-transform: uppercase;
    font-size: 9px;
    font-weight: 800;
    padding: 1px 5px;
    border-radius: 5px;
    background: var(--m3-coral-container);
    color: var(--m3-on-coral-container);
  }

  .doc-badge.ok {
    background: var(--m3-teal-container);
    color: var(--m3-on-teal-container);
  }

  .doc-name {
    color: var(--m3-ink);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .dpad {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 6px;
  }

  .transfer-row {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding-top: 6px;
    border-top: 1px solid var(--m3-card-border);
  }

  .file-name {
    font-size: 11px;
    font-weight: 600;
    color: var(--m3-ink);
    white-space: nowrap;
    overflow: hidden;
  }

  .state-tag {
    font-size: 9px;
    font-weight: 800;
    text-transform: uppercase;
    color: var(--m3-primary);
    flex-shrink: 0;
  }

  .muted-note {
    font-size: 11px;
    color: var(--m3-ink-muted);
  }
</style>
