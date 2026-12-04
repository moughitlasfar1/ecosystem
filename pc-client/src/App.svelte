<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import QRCode from 'qrcode';
  import type {
    AdbDeviceInfo,
    HubStatus,
    PairedPeer,
    PendingPairInfo,
    SharedFileEntry,
  } from './lib/types';

  type TabId = 'control' | 'files' | 'link';

  let activeTab = $state<TabId>('control');
  let status: HubStatus | null = $state(null);
  let adbTargets: AdbDeviceInfo[] = $state([]);
  let receivedFiles: SharedFileEntry[] = $state([]);
  let activeTarget = $state<'tv' | 'phone'>('tv');

  let remoteText = $state('');
  let showNumpad = $state(false);
  let toastMsg = $state('');
  let toastTimer: ReturnType<typeof setTimeout> | null = null;

  let screenSnap = $state('');
  let loadingSnap = $state(false);
  let dragStart: { x: number; y: number } | null = null;

  let selectedFilePath = $state('');
  let castMediaType = $state<'video' | 'audio' | 'image'>('video');
  let sendingFile = $state(false);

  let qrDataUrl = $state('');
  let lastQrUri = '';
  let copiedUri = $state(false);

  const tvApps = [
    { name: 'YouTube', pkg: 'com.google.android.youtube.tv', bg: '#4a1b1b', fg: '#ffb4ab' },
    { name: 'Netflix', pkg: 'com.netflix.ninja', bg: '#4e1920', fg: '#ffb3b8' },
    { name: 'Prime', pkg: 'com.amazon.amazonvideo.livingroom', bg: '#11354d', fg: '#9cd3ff' },
    { name: 'Shahid', pkg: 'net.mbc.shahidTV', bg: '#123829', fg: '#8ce6b8' },
    { name: 'Stremio', pkg: 'com.stremio.one', bg: '#2e1f4d', fg: '#d6bcff' },
    { name: 'Spotify', pkg: 'com.spotify.tv.android', bg: '#153821', fg: '#96eead' },
    { name: 'SmartFlix', pkg: 'com.iptvsmartflixplayer', bg: '#422d12', fg: '#ffd08a' },
    { name: 'YTV Pro', pkg: 'com.ytv.pronew', bg: '#1a2f52', fg: '#adc8ff' },
    { name: 'Play Store', pkg: 'com.android.vending', bg: '#123836', fg: '#8be8e0' },
    { name: 'Settings', pkg: 'com.android.tv.settings', bg: '#272f3d', fg: '#cfd7e6' },
  ];

  const phoneApps = [
    { name: 'Chrome', pkg: 'com.android.chrome', bg: '#1a2f52', fg: '#adc8ff' },
    { name: 'YouTube', pkg: 'com.google.android.youtube', bg: '#4a1b1b', fg: '#ffb4ab' },
    { name: 'WhatsApp', pkg: 'com.whatsapp', bg: '#153821', fg: '#96eead' },
    { name: 'Messages', pkg: 'com.google.android.apps.messaging', bg: '#11354d', fg: '#9cd3ff' },
    { name: 'Camera', pkg: 'com.google.android.GoogleCamera', bg: '#2e1f4d', fg: '#d6bcff' },
    { name: 'Settings', pkg: 'com.android.settings', bg: '#272f3d', fg: '#cfd7e6' },
  ];

  function showToast(msg: string) {
    toastMsg = msg;
    if (toastTimer) clearTimeout(toastTimer);
    toastTimer = setTimeout(() => (toastMsg = ''), 3200);
  }

  function currentDevice(): AdbDeviceInfo | undefined {
    return adbTargets.find((d) => d.target === activeTarget);
  }

  function tvDevice(): AdbDeviceInfo | undefined {
    return adbTargets.find((d) => d.target === 'tv');
  }

  function phoneDevice(): AdbDeviceInfo | undefined {
    return adbTargets.find((d) => d.target === 'phone');
  }

  async function updateQr(uri: string) {
    if (!uri) {
      qrDataUrl = '';
      lastQrUri = '';
      return;
    }
    if (uri === lastQrUri) return;
    lastQrUri = uri;
    try {
      qrDataUrl = await QRCode.toDataURL(uri, {
        width: 148,
        margin: 1,
        color: { dark: '#e3e7f2', light: '#161a23' },
      });
    } catch {
      qrDataUrl = '';
    }
  }

  async function refreshStatus() {
    try {
      const [next, targets, files] = await Promise.all([
        invoke<HubStatus>('get_hub_status'),
        invoke<AdbDeviceInfo[]>('list_adb_targets'),
        invoke<SharedFileEntry[]>('list_received_files'),
      ]);
      status = next;
      adbTargets = targets;
      receivedFiles = files;
      await updateQr(next.pairing_uri);
    } catch {
      // Ignore transient preview errors
    }
  }

  function formatBytes(bytes: number): string {
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
    if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
    return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
  }

  async function sendKey(key: string) {
    try {
      await invoke('send_device_key', { target: activeTarget, key });
    } catch (err) {
      showToast(String(err));
    }
  }

  async function sendText() {
    const t = remoteText.trim();
    if (!t) return;
    await invoke('send_device_text', { target: activeTarget, text: t });
    remoteText = '';
    showToast(`Sent text to ${activeTarget === 'tv' ? 'Android TV' : 'Pixel Phone'}`);
  }

  async function launchApp(pkg: string, name: string) {
    await invoke('launch_device_app', { target: activeTarget, packageName: pkg });
    showToast(`Opening ${name}`);
  }

  async function openMirror() {
    try {
      const msg = await invoke<string>('open_live_mirror', { target: activeTarget });
      showToast(msg);
    } catch (err) {
      showToast(`Mirror unavailable: ${err}`);
    }
  }

  async function refreshSnapshot() {
    loadingSnap = true;
    try {
      screenSnap = await invoke<string>('capture_device_screen', { target: activeTarget });
    } catch (err) {
      showToast(`Preview failed: ${err}`);
    } finally {
      loadingSnap = false;
    }
  }

  function mapToDeviceCoords(e: MouseEvent) {
    const img = e.currentTarget as HTMLImageElement;
    const rect = img.getBoundingClientRect();
    const dev = currentDevice();
    const w = dev?.width ?? (activeTarget === 'tv' ? 1920 : 1008);
    const h = dev?.height ?? (activeTarget === 'tv' ? 1080 : 2244);
    return {
      x: Math.round(((e.clientX - rect.left) / rect.width) * w),
      y: Math.round(((e.clientY - rect.top) / rect.height) * h),
    };
  }

  function onSnapDown(e: MouseEvent) {
    e.preventDefault();
    dragStart = mapToDeviceCoords(e);
  }

  async function onSnapUp(e: MouseEvent) {
    if (!dragStart) return;
    const end = mapToDeviceCoords(e);
    if (Math.hypot(end.x - dragStart.x, end.y - dragStart.y) < 24) {
      await invoke('send_device_tap', { target: activeTarget, x: end.x, y: end.y });
    } else {
      await invoke('send_device_swipe', {
        target: activeTarget,
        x1: dragStart.x,
        y1: dragStart.y,
        x2: end.x,
        y2: end.y,
        durationMs: 200,
      });
    }
    dragStart = null;
    setTimeout(refreshSnapshot, 320);
  }

  async function browseFile() {
    try {
      const picked = await invoke<string | null>('pick_local_file');
      if (picked) selectedFilePath = picked;
    } catch {
      // User cancelled picker
    }
  }

  async function sendFileTo(target: 'phone' | 'tv') {
    if (!selectedFilePath.trim()) {
      await browseFile();
      if (!selectedFilePath.trim()) return;
    }
    sendingFile = true;
    showToast(`Sending to ${target === 'tv' ? 'Android TV' : 'Pixel Phone'}...`);
    try {
      const res = await invoke<string>('send_file_to_device', {
        target,
        filePath: selectedFilePath.trim(),
      });
      showToast(res);
    } catch (err) {
      showToast(`Transfer failed: ${err}`);
    } finally {
      sendingFile = false;
    }
  }

  async function castFile(overridePath?: string) {
    const path = (overridePath ?? selectedFilePath).trim();
    if (!path) {
      await browseFile();
      return;
    }
    try {
      await invoke<string>('cast_local_file', {
        filePath: path,
        mediaType: castMediaType,
        title: path.split(/[\\/]/).pop() ?? 'Local Media',
      });
      showToast(`Casting ${path.split(/[\\/]/).pop()} to TV`);
    } catch (err) {
      showToast(`Cast error: ${err}`);
    }
  }

  async function enablePairingMode() {
    await invoke<string>('enable_pairing_mode');
    await refreshStatus();
    showToast('Pairing window open for 2 minutes');
  }

  async function disablePairingMode() {
    await invoke('disable_pairing_mode');
    await refreshStatus();
    showToast('Pairing mode closed');
  }

  async function rotatePin() {
    await invoke<string>('rotate_pairing_pin');
    await refreshStatus();
    showToast('New 6-digit PIN generated (2 min window)');
  }

  async function resolvePendingPair(req: PendingPairInfo, approved: boolean) {
    await invoke<boolean>('approve_pending_pair', {
      deviceId: req.device_id,
      approved,
      input: req.default_permissions.input,
      clipboard: req.default_permissions.clipboard,
      files: req.default_permissions.files,
    });
    await refreshStatus();
    showToast(approved ? `Approved ${req.device_name}` : `Denied ${req.device_name}`);
  }

  async function revokePeer(peer: PairedPeer) {
    await invoke<boolean>('revoke_peer', { deviceId: peer.device_id });
    await refreshStatus();
    showToast(`Revoked ${peer.device_name}`);
  }

  async function togglePeerPerm(peer: PairedPeer, perm: 'input' | 'clipboard' | 'files') {
    const next = { ...peer.permissions, [perm]: !peer.permissions[perm] };
    await invoke('update_peer_permissions', {
      deviceId: peer.device_id,
      input: next.input,
      clipboard: next.clipboard,
      files: next.files,
    });
    await refreshStatus();
  }

  function formatCountdown(secs: number): string {
    const m = Math.floor(secs / 60);
    const s = secs % 60;
    return `${m}:${s.toString().padStart(2, '0')}`;
  }

  async function copyPairingUri() {
    if (!status?.pairing_uri) return;
    await navigator.clipboard.writeText(status.pairing_uri);
    copiedUri = true;
    showToast('Pair URI copied');
    setTimeout(() => (copiedUri = false), 2000);
  }

  async function clearNotifications() {
    await invoke('clear_notifications');
    await refreshStatus();
  }

  async function openFolder() {
    await invoke('open_received_folder');
  }

  onMount(() => {
    refreshStatus();
    const timer = setInterval(refreshStatus, 1500);
    return () => clearInterval(timer);
  });
</script>

<div class="app">
  <!-- Expressive Top Bar -->
  <header class="topbar">
    <div class="brand">
      <div class="logo-dot"></div>
      <div>
        <h1>Ecosystem</h1>
        <div class="live-pills">
          <span class="chip" class:online={status?.input_ready}>
            PC {status?.input_ready ? 'Ready' : 'Standby'}
          </span>
          <span class="chip" class:online={!!phoneDevice()}>
            {phoneDevice() ? 'Pixel Linked' : 'Pixel Offline'}
          </span>
          <span class="chip" class:online={!!tvDevice()}>
            {tvDevice() ? 'TV Linked' : 'TV Offline'}
          </span>
        </div>
      </div>
    </div>

    <!-- M3 Expressive Segmented Navigation Pill (Tesler's Law: 3 focused spaces) -->
    <nav class="nav-pill" aria-label="Main sections">
      <button class:active={activeTab === 'control'} onclick={() => (activeTab = 'control')}>
        Control
      </button>
      <button class:active={activeTab === 'files'} onclick={() => (activeTab = 'files')}>
        Files & Cast
      </button>
      <button class:active={activeTab === 'link'} onclick={() => (activeTab = 'link')}>
        Link & Alerts
        {#if status && status.recent_notifications.length > 0}
          <span class="count-dot">{status.recent_notifications.length}</span>
        {/if}
      </button>
    </nav>
  </header>

  <main class="content">
    {#if activeTab === 'control'}
      <section class="expressive-card">
        <div class="section-head">
          <div class="device-switcher">
            <button
              class="seg-btn"
              class:selected={activeTarget === 'tv'}
              onclick={() => { activeTarget = 'tv'; screenSnap = ''; }}
            >
              Android TV
            </button>
            <button
              class="seg-btn"
              class:selected={activeTarget === 'phone'}
              onclick={() => { activeTarget = 'phone'; screenSnap = ''; }}
            >
              Pixel Phone
            </button>
          </div>

          <div class="hero-actions">
            <button class="btn-primary" onclick={openMirror}>
              60fps Live Mirror
            </button>
            <button class="btn-tonal" onclick={refreshSnapshot} disabled={loadingSnap}>
              {loadingSnap ? 'Capturing...' : screenSnap ? 'Refresh View' : 'Quick Preview'}
            </button>
          </div>
        </div>

        <!-- Expressive App Shortcuts Strip -->
        <div class="apps-row">
          {#each activeTarget === 'tv' ? tvApps : phoneApps as app}
            <button
              class="app-pill"
              style="background:{app.bg};color:{app.fg}"
              onclick={() => launchApp(app.pkg, app.name)}
            >
              {app.name}
            </button>
          {/each}
        </div>

        <div class="control-stage">
          <div class="deck-area">
            <div class="deck-row">
              <!-- Volume Rocker -->
              <div class="rocker">
                <button onclick={() => sendKey('VolumeUp')}>+</button>
                <span>VOL</span>
                <button onclick={() => sendKey('VolumeDown')}>−</button>
              </div>

              <!-- Sculpted Pixel Circular D-Pad -->
              <div class="dpad-ring">
                <button class="dp up" onclick={() => sendKey('DpadUp')}>▲</button>
                <button class="dp down" onclick={() => sendKey('DpadDown')}>▼</button>
                <button class="dp left" onclick={() => sendKey('DpadLeft')}>◀</button>
                <button class="dp right" onclick={() => sendKey('DpadRight')}>▶</button>
                <button class="dp-ok" onclick={() => sendKey('DpadCenter')}>OK</button>
              </div>

              <!-- Channel or Phone Quick Rocker -->
              {#if activeTarget === 'tv'}
                <div class="rocker">
                  <button onclick={() => sendKey('ChannelUp')}>▲</button>
                  <span>CH</span>
                  <button onclick={() => sendKey('ChannelDown')}>▼</button>
                </div>
              {:else}
                <div class="rocker">
                  <button onclick={() => sendKey('WakeUp')}>☀</button>
                  <span>PWR</span>
                  <button onclick={() => sendKey('Power')}>⏻</button>
                </div>
              {/if}

              <!-- Core Actions Grid -->
              <div class="quick-grid">
                <button class="tile-btn" onclick={() => sendKey('Back')}>Back</button>
                <button class="tile-btn" onclick={() => sendKey('Home')}>Home</button>
                {#if activeTarget === 'tv'}
                  <button class="tile-btn accent" onclick={() => sendKey('Voice')}>Voice</button>
                  <button class="tile-btn" onclick={() => sendKey('Menu')}>Menu</button>
                  <button class="tile-btn" onclick={() => sendKey('VolumeMute')}>Mute</button>
                  <button class="tile-btn" onclick={() => sendKey('MediaPlayPause')}>Play/Pause</button>
                  <button class="tile-btn" onclick={() => sendKey('TvInput')}>Input</button>
                  <button class="tile-btn" class:accent={showNumpad} onclick={() => (showNumpad = !showNumpad)}>123</button>
                {:else}
                  <button class="tile-btn" onclick={() => sendKey('Recents')}>Recents</button>
                  <button class="tile-btn accent" onclick={() => sendKey('Notifications')}>Alerts</button>
                  <button class="tile-btn" onclick={() => sendKey('VolumeMute')}>Mute</button>
                  <button class="tile-btn" onclick={() => sendKey('MediaPlayPause')}>Play/Pause</button>
                  <button class="tile-btn" onclick={() => sendKey('Camera')}>Camera</button>
                  <button class="tile-btn" onclick={() => sendKey('MediaNext')}>Next</button>
                {/if}
              </div>
            </div>

            {#if showNumpad && activeTarget === 'tv'}
              <div class="numpad">
                {#each ['1', '2', '3', '4', '5', '6', '7', '8', '9', '0'] as n}
                  <button class="num-btn" onclick={() => sendKey(`Num${n}`)}>{n}</button>
                {/each}
              </div>
            {/if}

            <!-- Seamless Keyboard Input Bar -->
            <div class="type-bar">
              <input
                type="text"
                bind:value={remoteText}
                onkeydown={(e) => e.key === 'Enter' && sendText()}
                placeholder={`Type directly into ${activeTarget === 'tv' ? 'Android TV' : 'Pixel Phone'}...`}
              />
              <button class="btn-primary" onclick={sendText}>Send</button>
              <button class="btn-tonal" onclick={() => sendKey('Backspace')}>⌫</button>
              <button class="btn-tonal" onclick={() => sendKey('Return')}>↵</button>
            </div>
          </div>

          {#if screenSnap}
            <div class="preview-card">
              <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
              <img
                src={screenSnap}
                alt="Interactive screen preview"
                class="preview-img"
                class:phone-preview={activeTarget === 'phone'}
                onmousedown={onSnapDown}
                onmouseup={onSnapUp}
                draggable="false"
              />
              <span class="preview-hint">Click to tap • Drag to swipe</span>
            </div>
          {/if}
        </div>
      </section>

    {:else if activeTab === 'files'}
      <section class="expressive-card">
        <div class="section-head">
          <div>
            <h2>Instant LAN File Share</h2>
            <p class="sub">Direct Wi-Fi transfer with zero cloud uploads</p>
          </div>
          <button class="btn-tonal" onclick={openFolder}>Open Downloads Folder</button>
        </div>

        <div class="file-picker-bar">
          <button class="btn-tonal" onclick={browseFile}>Choose File</button>
          <input
            type="text"
            bind:value={selectedFilePath}
            placeholder="Pick any photo, video, APK, or document..."
          />
          <select bind:value={castMediaType}>
            <option value="video">Video</option>
            <option value="audio">Audio</option>
            <option value="image">Image</option>
          </select>
        </div>

        <div class="send-hero-row">
          <button class="hero-send" onclick={() => sendFileTo('phone')} disabled={sendingFile}>
            <span class="hero-title">Send to Pixel</span>
            <span class="hero-sub">Downloads/Ecosystem</span>
          </button>
          <button class="hero-send" onclick={() => sendFileTo('tv')} disabled={sendingFile}>
            <span class="hero-title">Send to Android TV</span>
            <span class="hero-sub">Downloads/Ecosystem</span>
          </button>
          <button class="hero-send cast" onclick={() => castFile()}>
            <span class="hero-title">Cast Live to TV</span>
            <span class="hero-sub">Instant LAN stream</span>
          </button>
        </div>
      </section>

      <section class="expressive-card">
        <div class="section-head">
          <h2>Shared & Received Files ({receivedFiles.length})</h2>
        </div>
        {#if receivedFiles.length === 0}
          <p class="empty">Files sent from your Pixel appear here automatically.</p>
        {:else}
          <ul class="m3-list">
            {#each receivedFiles as f}
              <li>
                <div class="list-info">
                  <strong>{f.name}</strong>
                  <span>{formatBytes(f.size_bytes)}</span>
                </div>
                <div class="list-actions">
                  <button class="btn-tonal" onclick={() => { selectedFilePath = f.path; sendFileTo('tv'); }}>
                    Send to TV
                  </button>
                  <button class="btn-tonal" onclick={() => castFile(f.path)}>Cast</button>
                </div>
              </li>
            {/each}
          </ul>
        {/if}
      </section>

    {:else}
      {#if status && status.pending_pairs.length > 0}
        <section class="expressive-card confirm-banner">
          {#each status.pending_pairs as req}
            <div class="confirm-row">
              <div>
                <h2>Confirm Pairing: {req.device_name}?</h2>
                <p class="sub">
                  SHA-256 Fingerprint: <code>{req.fingerprint}</code> ({req.device_type})
                </p>
              </div>
              <div class="list-actions">
                <button class="btn-tonal" onclick={() => resolvePendingPair(req, false)}>Deny</button>
                <button class="btn-primary" onclick={() => resolvePendingPair(req, true)}>Approve</button>
              </div>
            </div>
          {/each}
        </section>
      {/if}

      <div class="two-col">
        <section class="expressive-card">
          <div class="section-head">
            <h2>Pair New Device</h2>
            {#if status?.pairing_open}
              <div class="list-actions">
                <button class="btn-tonal" onclick={rotatePin}>New PIN</button>
                <button class="btn-tonal" onclick={disablePairingMode}>Close</button>
              </div>
            {:else}
              <button class="btn-primary" onclick={enablePairingMode}>Enable Pairing (2 min)</button>
            {/if}
          </div>

          {#if status?.pairing_open}
            <div class="pair-flex">
              <div class="pin-display">
                <span class="sub">
                  Pairing Open • {formatCountdown(status.pairing_remaining_secs)} remaining
                </span>
                <div class="pin-digits">{status.pairing_pin}</div>
                <p class="sub" style="margin-top:8px">
                  {status.ip}:{status.ws_port} • FP: <code>{status.fingerprint}</code>
                </p>
                <button class="btn-tonal" style="margin-top:10px" onclick={copyPairingUri}>
                  {copiedUri ? 'Copied!' : 'Copy Pair Link'}
                </button>
              </div>
              {#if qrDataUrl}
                <div class="qr-card">
                  <img src={qrDataUrl} alt="Pairing QR" width="136" height="136" />
                </div>
              {/if}
            </div>
          {:else}
            <p class="empty">
              Pairing is closed by default. Click <strong>Enable Pairing (2 min)</strong> to generate a temporary PIN and QR code with fingerprint <code>{status?.fingerprint ?? '...'}</code>.
            </p>
          {/if}
        </section>

        <section class="expressive-card">
          <div class="section-head">
            <h2>Paired Devices ({status?.paired_peers.length ?? 0})</h2>
          </div>
          {#if status && status.paired_peers.length > 0}
            <ul class="m3-list">
              {#each status.paired_peers as peer}
                <li class="peer-row">
                  <div class="list-info">
                    <strong>{peer.device_name}</strong>
                    <span>{peer.device_type} • FP: <code>{peer.fingerprint || 'legacy'}</code></span>
                  </div>
                  <div class="list-actions">
                    <button
                      class={peer.permissions.input ? 'perm-chip on' : 'perm-chip'}
                      onclick={() => togglePeerPerm(peer, 'input')}
                    >Input</button>
                    <button
                      class={peer.permissions.clipboard ? 'perm-chip on' : 'perm-chip'}
                      onclick={() => togglePeerPerm(peer, 'clipboard')}
                    >Clip</button>
                    <button
                      class={peer.permissions.files ? 'perm-chip on' : 'perm-chip'}
                      onclick={() => togglePeerPerm(peer, 'files')}
                    >Files</button>
                    <button class="btn-revoke" onclick={() => revokePeer(peer)}>Revoke</button>
                  </div>
                </li>
              {/each}
            </ul>
          {:else}
            <p class="empty">No paired devices yet.</p>
          {/if}
        </section>
      </div>

      <section class="expressive-card" style="margin-top: 16px;">
        <div class="section-head">
          <h2>Phone Notifications</h2>
          {#if status && status.recent_notifications.length > 0}
            <button class="btn-tonal" onclick={clearNotifications}>Clear</button>
          {/if}
        </div>
        {#if status && status.recent_notifications.length > 0}
          <ul class="m3-list">
            {#each status.recent_notifications as n}
              <li class="notif-item">
                <div class="notif-meta">
                  <strong>{n.app_name}</strong>
                  <span>{new Date(n.timestamp).toLocaleTimeString()}</span>
                </div>
                <div class="notif-title">{n.title}</div>
                {#if n.body}<div class="sub">{n.body}</div>{/if}
              </li>
            {/each}
          </ul>
        {:else}
          <p class="empty">Phone notifications mirror here and pop up on your Android TV automatically.</p>
        {/if}
      </section>
    {/if}
  </main>

  {#if toastMsg}
    <div class="snackbar">{toastMsg}</div>
  {/if}
</div>

<style>
  .app {
    min-height: 100vh;
    max-width: 1020px;
    margin: 0 auto;
    padding: 20px 24px 36px;
    display: flex;
    flex-direction: column;
    gap: 18px;
  }

  .topbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    flex-wrap: wrap;
  }

  .brand {
    display: flex;
    align-items: center;
    gap: 14px;
  }

  .logo-dot {
    width: 42px;
    height: 42px;
    border-radius: 16px;
    background: linear-gradient(135deg, var(--md-primary), #6dd58c);
    box-shadow: 0 6px 20px rgba(168, 199, 250, 0.22);
  }

  h1 {
    margin: 0;
    font-size: 1.45rem;
    font-weight: 700;
    letter-spacing: -0.02em;
  }

  h2 {
    margin: 0;
    font-size: 1.12rem;
    font-weight: 600;
    letter-spacing: -0.01em;
  }

  .sub {
    margin: 4px 0 0;
    color: var(--md-on-surface-variant);
    font-size: 0.84rem;
  }

  .live-pills {
    display: flex;
    gap: 6px;
    margin-top: 5px;
    flex-wrap: wrap;
  }

  .chip {
    font-size: 0.72rem;
    font-weight: 600;
    padding: 3px 10px;
    border-radius: var(--radius-pill);
    background: var(--md-surface-container);
    color: var(--md-on-surface-variant);
  }

  .chip.online {
    background: var(--md-tertiary-container);
    color: var(--md-on-tertiary-container);
  }

  .nav-pill {
    display: inline-flex;
    background: var(--md-surface-low);
    padding: 5px;
    border-radius: var(--radius-pill);
    gap: 4px;
  }

  .nav-pill button {
    border: none;
    background: transparent;
    color: var(--md-on-surface-variant);
    padding: 10px 18px;
    border-radius: var(--radius-pill);
    font-weight: 600;
    font-size: 0.86rem;
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    transition: background 180ms ease, color 180ms ease;
  }

  .nav-pill button.active {
    background: var(--md-primary-container);
    color: var(--md-on-primary-container);
  }

  .count-dot {
    background: var(--md-primary);
    color: var(--md-on-primary);
    font-size: 0.7rem;
    padding: 1px 6px;
    border-radius: var(--radius-pill);
  }

  .content {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .expressive-card {
    background: var(--md-surface-container);
    border-radius: var(--radius-xl);
    padding: 22px;
  }

  .section-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-bottom: 16px;
    flex-wrap: wrap;
  }

  .device-switcher {
    display: inline-flex;
    background: var(--md-surface-low);
    padding: 4px;
    border-radius: var(--radius-pill);
    gap: 4px;
  }

  .seg-btn {
    border: none;
    background: transparent;
    color: var(--md-on-surface-variant);
    padding: 9px 18px;
    border-radius: var(--radius-pill);
    font-weight: 600;
    font-size: 0.86rem;
    cursor: pointer;
    transition: all 180ms ease;
  }

  .seg-btn.selected {
    background: var(--md-primary);
    color: var(--md-on-primary);
  }

  .hero-actions {
    display: flex;
    gap: 8px;
  }

  .btn-primary {
    border: none;
    background: var(--md-primary);
    color: var(--md-on-primary);
    padding: 10px 18px;
    border-radius: var(--radius-pill);
    font-weight: 600;
    font-size: 0.86rem;
    cursor: pointer;
    transition: transform 120ms ease, filter 150ms ease;
  }

  .btn-primary:hover { filter: brightness(1.06); }
  .btn-primary:active { transform: scale(0.97); }

  .btn-tonal {
    border: none;
    background: var(--md-secondary-container);
    color: var(--md-on-secondary-container);
    padding: 10px 16px;
    border-radius: var(--radius-pill);
    font-weight: 600;
    font-size: 0.84rem;
    cursor: pointer;
    transition: transform 120ms ease, background 150ms ease;
  }

  .btn-tonal:hover { background: var(--md-surface-highest); }
  .btn-tonal:active { transform: scale(0.97); }

  .apps-row {
    display: flex;
    gap: 8px;
    overflow-x: auto;
    padding-bottom: 4px;
    margin-bottom: 18px;
  }

  .app-pill {
    border: none;
    padding: 9px 16px;
    border-radius: var(--radius-pill);
    font-weight: 600;
    font-size: 0.82rem;
    cursor: pointer;
    white-space: nowrap;
    transition: transform 120ms ease, filter 150ms ease;
  }

  .app-pill:hover { filter: brightness(1.12); }
  .app-pill:active { transform: scale(0.95); }

  .control-stage {
    display: flex;
    gap: 20px;
    align-items: flex-start;
  }

  .deck-area {
    flex: 1;
    min-width: 0;
  }

  .deck-row {
    display: flex;
    align-items: center;
    gap: 18px;
    flex-wrap: wrap;
  }

  .rocker {
    width: 60px;
    background: var(--md-surface-high);
    border-radius: var(--radius-pill);
    padding: 6px 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
  }

  .rocker button {
    width: 46px;
    height: 46px;
    border: none;
    border-radius: 50%;
    background: transparent;
    color: var(--md-on-surface);
    font-size: 1.25rem;
    font-weight: 600;
    cursor: pointer;
  }

  .rocker button:hover { background: var(--md-surface-highest); }
  .rocker span { font-size: 0.7rem; font-weight: 700; color: var(--md-on-surface-variant); }

  .dpad-ring {
    position: relative;
    width: 184px;
    height: 184px;
    border-radius: 50%;
    background: var(--md-surface-high);
    display: flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }

  .dp {
    position: absolute;
    width: 46px;
    height: 46px;
    border: none;
    border-radius: 50%;
    background: transparent;
    color: var(--md-on-surface);
    font-size: 1rem;
    cursor: pointer;
  }

  .dp:hover { background: var(--md-surface-highest); }
  .dp.up { top: 8px; }
  .dp.down { bottom: 8px; }
  .dp.left { left: 8px; }
  .dp.right { right: 8px; }

  .dp-ok {
    width: 68px;
    height: 68px;
    border: none;
    border-radius: 50%;
    background: var(--md-primary);
    color: var(--md-on-primary);
    font-size: 0.95rem;
    font-weight: 700;
    cursor: pointer;
    box-shadow: 0 4px 14px rgba(168, 199, 250, 0.25);
  }

  .dp-ok:active { transform: scale(0.94); }

  .quick-grid {
    flex: 1;
    min-width: 240px;
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 10px;
  }

  .tile-btn {
    border: none;
    background: var(--md-surface-high);
    color: var(--md-on-surface);
    padding: 13px 12px;
    border-radius: var(--radius-lg);
    font-weight: 600;
    font-size: 0.85rem;
    cursor: pointer;
    transition: background 140ms ease, transform 100ms ease;
  }

  .tile-btn:hover { background: var(--md-surface-highest); }
  .tile-btn:active { transform: scale(0.96); }
  .tile-btn.accent {
    background: var(--md-primary-container);
    color: var(--md-on-primary-container);
  }

  .numpad {
    display: grid;
    grid-template-columns: repeat(10, minmax(0, 1fr));
    gap: 8px;
    margin-top: 14px;
  }

  .num-btn {
    border: none;
    background: var(--md-surface-low);
    color: var(--md-on-surface);
    padding: 11px 0;
    border-radius: var(--radius-md);
    font-weight: 600;
    cursor: pointer;
  }

  .num-btn:hover { background: var(--md-surface-highest); }

  .type-bar {
    display: flex;
    gap: 8px;
    margin-top: 16px;
  }

  input,
  select {
    background: var(--md-surface-low);
    color: var(--md-on-surface);
    border: 1px solid var(--md-outline-variant);
    border-radius: var(--radius-pill);
    padding: 11px 16px;
    font-size: 0.88rem;
    outline: none;
  }

  input:focus { border-color: var(--md-primary); }
  input { flex: 1; min-width: 0; }

  .preview-card {
    background: var(--md-surface-low);
    border-radius: var(--radius-lg);
    padding: 10px;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
  }

  .preview-img {
    display: block;
    max-width: 300px;
    max-height: 260px;
    border-radius: var(--radius-md);
    cursor: crosshair;
  }

  .preview-img.phone-preview {
    max-width: 165px;
    max-height: 340px;
  }

  .preview-hint {
    font-size: 0.72rem;
    color: var(--md-on-surface-variant);
  }

  .file-picker-bar {
    display: flex;
    gap: 10px;
    margin-bottom: 16px;
  }

  .send-hero-row {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 12px;
  }

  .hero-send {
    border: none;
    background: var(--md-primary-container);
    color: var(--md-on-primary-container);
    border-radius: var(--radius-lg);
    padding: 18px 16px;
    text-align: left;
    cursor: pointer;
    display: flex;
    flex-direction: column;
    gap: 4px;
    transition: transform 130ms ease, filter 150ms ease;
  }

  .hero-send.cast {
    background: var(--md-tertiary-container);
    color: var(--md-on-tertiary-container);
  }

  .hero-send:hover { filter: brightness(1.1); }
  .hero-send:active { transform: scale(0.98); }
  .hero-title { font-size: 0.98rem; font-weight: 700; }
  .hero-sub { font-size: 0.78rem; opacity: 0.8; }

  .m3-list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 10px;
    max-height: 260px;
    overflow-y: auto;
  }

  .m3-list li {
    background: var(--md-surface-low);
    border-radius: var(--radius-lg);
    padding: 12px 16px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }

  .m3-list li.notif-item {
    display: block;
  }

  .list-info { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
  .list-info strong { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .list-info span { font-size: 0.78rem; color: var(--md-on-surface-variant); }
  .list-actions { display: flex; gap: 8px; }

  .two-col {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 16px;
  }

  .pair-flex {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 16px;
  }

  .pin-digits {
    font-size: 2.1rem;
    font-weight: 700;
    letter-spacing: 0.2em;
    color: var(--md-primary);
    font-family: ui-monospace, monospace;
    margin-top: 4px;
  }

  .qr-card {
    background: var(--md-surface-low);
    padding: 10px;
    border-radius: var(--radius-lg);
  }

  .notif-meta {
    display: flex;
    justify-content: space-between;
    font-size: 0.78rem;
    color: var(--md-primary);
    margin-bottom: 4px;
  }

  .notif-title { font-weight: 600; font-size: 0.92rem; }
  .empty { color: var(--md-on-surface-variant); font-size: 0.88rem; margin: 4px 0 0; }

  .confirm-banner {
    border: 1px solid rgba(168, 199, 250, 0.45);
    background: linear-gradient(135deg, rgba(168, 199, 250, 0.14), rgba(109, 213, 140, 0.08));
    margin-bottom: 14px;
  }

  .confirm-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 14px;
    flex-wrap: wrap;
  }

  .peer-row {
    flex-wrap: wrap;
  }

  .perm-chip {
    padding: 5px 10px;
    border-radius: 999px;
    border: 1px solid rgba(255, 255, 255, 0.14);
    background: transparent;
    color: var(--md-on-surface-variant);
    font-size: 0.74rem;
    font-weight: 600;
    cursor: pointer;
  }

  .perm-chip.on {
    background: rgba(109, 213, 140, 0.18);
    border-color: rgba(109, 213, 140, 0.5);
    color: #96eead;
  }

  .btn-revoke {
    padding: 5px 11px;
    border-radius: 999px;
    border: 1px solid rgba(255, 180, 171, 0.45);
    background: rgba(255, 180, 171, 0.12);
    color: #ffb4ab;
    font-size: 0.74rem;
    font-weight: 600;
    cursor: pointer;
  }

  .snackbar {
    position: fixed;
    bottom: 22px;
    left: 50%;
    transform: translateX(-50%);
    background: var(--md-on-surface);
    color: var(--md-surface);
    padding: 11px 20px;
    border-radius: var(--radius-pill);
    font-weight: 600;
    font-size: 0.86rem;
    box-shadow: 0 10px 30px rgba(0, 0, 0, 0.4);
    z-index: 50;
  }
</style>
