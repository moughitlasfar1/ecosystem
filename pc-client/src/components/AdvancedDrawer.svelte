<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import QRCode from 'qrcode';
  import { formatKeyMiddle, middleTruncate } from '../lib/format';
  import { THEME_PRESETS, type ThemeConfig, type ThemeMode, type ThemePreset } from '../lib/theme';
  import type {
    DoctorReport,
    HubStatus,
    PairedPeer,
    PendingPairInfo,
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
                status?.camera?.active ? 'stop_continuity_camera' : 'start_continuity_camera',
              )}
          >
            Camera: {status?.camera?.active ? 'On' : 'Off'}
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
