<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import QRCode from 'qrcode';
  import type { HubStatus } from '../lib/types';

  let {
    status,
    popoverShortcut,
    onDismiss,
    onOpenNetworkDrawer,
    onRefresh,
    onToast,
  }: {
    status: HubStatus | null;
    popoverShortcut: string;
    onDismiss: () => void;
    onOpenNetworkDrawer: () => void;
    onRefresh: () => void;
    onToast: (msg: string) => void;
  } = $props();

  let qrDataUrl = $state('');
  let lastQrUri = '';
  let testingShortcut = $state(false);
  let rescanning = $state(false);

  const hasPairedPeer = $derived((status?.paired_peers?.length ?? 0) > 0);
  const hasPendingPair = $derived((status?.pending_pairs?.length ?? 0) > 0);
  const lanReady = $derived(Boolean(status?.ip && status.ip !== '127.0.0.1'));

  $effect(() => {
    const uri = status?.pairing_uri ?? '';
    if (!status?.pairing_open || !uri) {
      qrDataUrl = '';
      lastQrUri = '';
      return;
    }
    if (uri === lastQrUri) return;
    lastQrUri = uri;
    QRCode.toDataURL(uri, { width: 84, margin: 1 })
      .then((url) => {
        if (lastQrUri === uri) qrDataUrl = url;
      })
      .catch(() => {});
  });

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

  async function testShortcut() {
    testingShortcut = true;
    try {
      await invoke('hide_main_popover');
      setTimeout(async () => {
        try {
          await invoke('toggle_main_popover');
          onToast(`${popoverShortcut} popover ready`);
        } catch {
          // Ignore outside Tauri
        } finally {
          testingShortcut = false;
        }
      }, 320);
    } catch (e) {
      testingShortcut = false;
      onToast(String(e));
    }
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
</script>

<section class="setup-card" aria-label="Quick Setup">
  <div class="setup-head">
    <div class="setup-title-row">
      <span class="setup-title">Quick Setup</span>
      <span class="setup-pill" class:ready={hasPairedPeer && lanReady}>
        {hasPairedPeer && lanReady ? 'Ready' : `${(hasPairedPeer ? 1 : 0) + (lanReady ? 1 : 0)}/2`}
      </span>
    </div>
    <button type="button" class="dismiss-btn" onclick={onDismiss}>
      {hasPairedPeer ? 'Done' : 'Skip'}
    </button>
  </div>

  <!-- Step 1: Trust a device -->
  <div class="step-row">
    <span class="dot" class:ok={hasPairedPeer}></span>
    <div class="step-body">
      <div class="step-top">
        <span class="step-name">1. Trust a device</span>
        {#if hasPendingPair}
          <button type="button" class="chip-btn primary" onclick={onOpenNetworkDrawer}>
            Review ({status?.pending_pairs?.length})
          </button>
        {:else if !hasPairedPeer}
          <button type="button" class="chip-btn primary" onclick={togglePairing}>
            {status?.pairing_open ? 'Hide PIN' : 'Show QR / PIN'}
          </button>
        {/if}
      </div>
      {#if hasPairedPeer}
        <div class="step-sub">{status?.paired_peers?.length} paired device(s) trusted</div>
      {:else if status?.pairing_open}
        <div class="pair-inline">
          {#if qrDataUrl}
            <img src={qrDataUrl} alt="Pairing QR" width="52" height="52" class="qr-mini" />
          {/if}
          <div>
            <div class="pin-mini">{status.pairing_pin}</div>
            <div class="step-sub">Expires in {status.pairing_remaining_secs}s</div>
          </div>
        </div>
      {:else}
        <div class="step-sub">Show a pairing PIN/QR for Phone or Smart TV</div>
      {/if}
    </div>
  </div>

  <!-- Step 2: System tray shortcut -->
  <div class="step-row">
    <span class="dot ok"></span>
    <div class="step-body">
      <div class="step-top">
        <span class="step-name">2. Tray shortcut</span>
        <button type="button" class="chip-btn" onclick={testShortcut} disabled={testingShortcut}>
          {testingShortcut ? 'Testing…' : 'Test'}
        </button>
      </div>
      <div class="step-sub">
        Press <span class="mono">{popoverShortcut}</span> to toggle anytime
      </div>
    </div>
  </div>

  <!-- Step 3: LAN Ready -->
  <div class="step-row">
    <span class="dot" class:ok={lanReady}></span>
    <div class="step-body">
      <div class="step-top">
        <span class="step-name">3. LAN Ready</span>
        <button type="button" class="chip-btn" onclick={rescanMdns} disabled={rescanning}>
          {rescanning ? 'Scanning…' : 'Rescan'}
        </button>
      </div>
      <div class="step-sub">
        {lanReady && status ? `mDNS active on ${status.ip}:${status.ws_port}` : 'Waiting for local Wi-Fi'}
      </div>
      <div class="vpn-tip">Tailscale or WireGuard enables cross-network use outside home Wi-Fi.</div>
    </div>
  </div>
</section>

<style>
  .setup-card {
    background: var(--m3-surface);
    border-radius: 16px;
    padding: 10px 12px;
    display: flex;
    flex-direction: column;
    gap: 8px;
    flex-shrink: 0;
    animation: setup-in 180ms var(--ease-out);
  }

  @keyframes setup-in {
    from {
      opacity: 0;
      transform: scale(0.96);
    }
    to {
      opacity: 1;
      transform: scale(1);
    }
  }

  .setup-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .setup-title-row {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .setup-title {
    font-size: 12px;
    font-weight: 800;
    color: var(--m3-ink);
  }

  .setup-pill {
    font-size: 10px;
    font-weight: 800;
    padding: 2px 7px;
    border-radius: 999px;
    background: var(--m3-primary-container, rgba(210, 105, 60, 0.16));
    color: var(--m3-primary);
  }

  .setup-pill.ready {
    background: rgba(34, 197, 94, 0.16);
    color: #22c55e;
  }

  .dismiss-btn {
    border: none;
    background: transparent;
    color: var(--m3-muted);
    font-size: 11px;
    font-weight: 700;
    cursor: pointer;
    padding: 2px 6px;
    border-radius: 8px;
    transition: opacity var(--motion-fast) var(--ease-out);
  }

  .dismiss-btn:hover {
    opacity: 0.78;
  }

  .step-row {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    padding: 7px 9px;
    border-radius: 12px;
    background: var(--m3-surface-low, rgba(128, 128, 128, 0.08));
  }

  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: #f59e0b;
    margin-top: 4px;
    flex-shrink: 0;
  }

  .dot.ok {
    background: #22c55e;
  }

  .step-body {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .step-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }

  .step-name {
    font-size: 11px;
    font-weight: 800;
    color: var(--m3-ink);
  }

  .step-sub {
    font-size: 10.5px;
    color: var(--m3-muted);
    line-height: 1.3;
  }

  .vpn-tip {
    font-size: 10px;
    color: var(--m3-muted);
    opacity: 0.85;
    line-height: 1.25;
  }

  .mono {
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    font-weight: 700;
    color: var(--m3-ink);
  }

  .chip-btn {
    border: none;
    height: 22px;
    padding: 0 8px;
    border-radius: 999px;
    background: var(--m3-surface);
    color: var(--m3-ink);
    font-size: 10px;
    font-weight: 700;
    cursor: pointer;
    flex-shrink: 0;
    transition: opacity var(--motion-fast) var(--ease-out);
  }

  .chip-btn.primary {
    background: var(--m3-primary);
    color: var(--md-sys-color-on-primary);
  }

  .chip-btn:disabled {
    opacity: 0.6;
    cursor: default;
  }

  .pair-inline {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 3px;
  }

  .qr-mini {
    border-radius: 6px;
    background: #fff;
    padding: 2px;
  }

  .pin-mini {
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    font-size: 15px;
    font-weight: 900;
    letter-spacing: 2px;
    color: var(--m3-primary);
  }
</style>
