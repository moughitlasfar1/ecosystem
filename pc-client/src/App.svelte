<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { getCurrentWebview } from '@tauri-apps/api/webview';
  import QRCode from 'qrcode';
  import type {
    AdbDeviceInfo,
    DeviceTelemetryInfo,
    DoctorReport,
    FileConsentMode,
    HubStatus,
    PairedPeer,
    PendingPairInfo,
    PendingTransferPrompt,
    SharedFileEntry,
    TransferSummary,
    UpdateCheckResult,
  } from './lib/types';

  type TabId = 'hub' | 'control' | 'studio' | 'files' | 'security';

  let activeTab = $state<TabId>('hub');
  let status: HubStatus | null = $state(null);
  let adbTargets: AdbDeviceInfo[] = $state([]);
  let receivedFiles: SharedFileEntry[] = $state([]);
  let activeTarget = $state<'tv' | 'phone'>('tv');
  let selectedPeerType = $state<'phone' | 'tv'>('phone');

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
  let handoffUrlInput = $state('');
  let replyDrafts = $state<Record<string, string>>({});
  let audioTarget = $state<'phone' | 'tv'>('phone');
  let cameraPreview = $state('');
  let ucTarget = $state<'phone' | 'tv'>('phone');
  let ucEdge = $state<'right' | 'left'>('right');
  let ucPointerLocked = $state(false);
  let ucCursorX = $state(0.5);
  let ucCursorY = $state(0.5);
  let ucDragStart: { x: number; y: number; clientX: number; clientY: number } | null = null;
  let ucLastMoveMs = 0;
  let dragHovering = $state(false);
  let droppedPaths = $state<string[]>([]);
  let ringingTarget = $state<'phone' | 'tv' | null>(null);
  let storageFolder = $state<'camera' | 'screenshots' | 'downloads' | 'documents'>('camera');
  let loadingStorage = $state(false);
  let updateInfo = $state<UpdateCheckResult | null>(null);
  let checkingUpdates = $state(false);
  let doctorReport = $state<DoctorReport | null>(null);
  let runningDoctor = $state(false);

  let qrDataUrl = $state('');
  let lastQrUri = '';
  let copiedUri = $state(false);

  const tvApps = [
    { name: 'YouTube', pkg: 'com.google.android.youtube.tv', bg: '#FFDBD0', fg: '#3A0B00' },
    { name: 'Netflix', pkg: 'com.netflix.ninja', bg: '#FFD6DC', fg: '#4E111B' },
    { name: 'Prime', pkg: 'com.amazon.amazonvideo.livingroom', bg: '#BDF0F1', fg: '#002021' },
    { name: 'Shahid', pkg: 'net.mbc.shahidTV', bg: '#D6F5E3', fg: '#0A3320' },
    { name: 'Stremio', pkg: 'com.stremio.one', bg: '#E0E0FF', fg: '#0A0C6B' },
    { name: 'Spotify', pkg: 'com.spotify.tv.android', bg: '#D6F5E3', fg: '#0A3320' },
    { name: 'SmartFlix', pkg: 'com.iptvsmartflixplayer', bg: '#FFE8C8', fg: '#422600' },
    { name: 'YTV Pro', pkg: 'com.ytv.pronew', bg: '#D6D6FA', fg: '#0A0C6B' },
    { name: 'Play Store', pkg: 'com.android.vending', bg: '#BDF0F1', fg: '#002021' },
    { name: 'Settings', pkg: 'com.android.tv.settings', bg: '#ECEBF8', fg: '#1B1B24' },
  ];

  const phoneApps = [
    { name: 'Chrome', pkg: 'com.android.chrome', bg: '#E0E0FF', fg: '#0A0C6B' },
    { name: 'YouTube', pkg: 'com.google.android.youtube', bg: '#FFDBD0', fg: '#3A0B00' },
    { name: 'WhatsApp', pkg: 'com.whatsapp', bg: '#D6F5E3', fg: '#0A3320' },
    { name: 'Messages', pkg: 'com.google.android.apps.messaging', bg: '#BDF0F1', fg: '#002021' },
    { name: 'Camera', pkg: 'com.android.GoogleCamera', bg: '#D6D6FA', fg: '#0A0C6B' },
    { name: 'Settings', pkg: 'com.android.settings', bg: '#ECEBF8', fg: '#1B1B24' },
  ];

  function showToast(msg: string) {
    toastMsg = msg;
    if (toastTimer) clearTimeout(toastTimer);
    toastTimer = setTimeout(() => (toastMsg = ''), 3200);
  }

  function formatFp(fp?: string): string {
    if (!fp) return '---- ----';
    const clean = fp.toUpperCase().replace(/[^A-F0-9]/g, '');
    if (clean.length >= 8) return `${clean.slice(0, 4)} ${clean.slice(4, 8)}`;
    return clean;
  }

  function formatCountdown(secs: number): string {
    const m = Math.floor(secs / 60);
    const s = secs % 60;
    return `${m}:${s.toString().padStart(2, '0')}`;
  }

  function formatBytes(bytes: number): string {
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
    if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
    return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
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

  function pairedPhone(): PairedPeer | undefined {
    return status?.paired_peers.find((p) => p.device_type === 'phone');
  }

  function pairedTv(): PairedPeer | undefined {
    return status?.paired_peers.find((p) => p.device_type === 'tv');
  }

  function telemetryFor(role: 'phone' | 'tv'): DeviceTelemetryInfo | undefined {
    return status?.peer_telemetry?.find((t) => t.device_type === role);
  }

  function formatTelemetry(t?: DeviceTelemetryInfo): string {
    if (!t) return '';
    const parts: string[] = [];
    if (t.device_type === 'phone') {
      parts.push(`${t.charging ? '⚡ ' : ''}${t.battery_pct}%`);
    }
    if (typeof t.wifi_rssi === 'number') {
      const bars = t.wifi_rssi >= -55 ? 'Strong' : t.wifi_rssi >= -70 ? 'Good' : 'Weak';
      parts.push(`Wi-Fi ${bars} (${t.wifi_rssi} dBm)`);
    }
    if (typeof t.storage_free_mb === 'number' && t.storage_free_mb > 0) {
      parts.push(`${(t.storage_free_mb / 1024).toFixed(1)} GB free`);
    }
    return parts.join(' · ');
  }

  function selectedPeer(): PairedPeer | undefined {
    if (!status) return undefined;
    const match = status.paired_peers.find((p) => p.device_type === selectedPeerType);
    return match ?? status.paired_peers[0];
  }

  function activeDeviceCount(): number {
    let count = 1; // This PC
    if (phoneDevice() || pairedPhone()) count += 1;
    if (tvDevice() || pairedTv()) count += 1;
    return count;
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
        width: 132,
        margin: 1,
        color: { dark: '#3A0B00', light: '#FFFFFF' },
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
      if (next.camera?.active && activeTab === 'studio') {
        const snap = await invoke<string | null>('get_camera_preview');
        if (snap) cameraPreview = snap;
      }
    } catch {
      // Ignore transient errors
    }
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
    showToast(`Sent text to ${activeTarget === 'tv' ? 'Android TV' : 'Phone'}`);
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

  function mapImgCoords(e: PointerEvent) {
    const img = e.currentTarget as HTMLImageElement;
    const rect = img.getBoundingClientRect();
    const dev = currentDevice();
    const w = dev?.width ?? (activeTarget === 'tv' ? 1920 : 1080);
    const h = dev?.height ?? (activeTarget === 'tv' ? 1080 : 2400);
    return {
      x: Math.round(((e.clientX - rect.left) / rect.width) * w),
      y: Math.round(((e.clientY - rect.top) / rect.height) * h),
    };
  }

  function onScreenPointerDown(e: PointerEvent) {
    dragStart = mapImgCoords(e);
  }

  async function onScreenPointerUp(e: PointerEvent) {
    if (!dragStart) return;
    const end = mapImgCoords(e);
    const dist = Math.hypot(end.x - dragStart.x, end.y - dragStart.y);
    if (dist < 24) {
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
      if (picked) {
        selectedFilePath = picked;
        const lower = picked.toLowerCase();
        if (lower.endsWith('.jpg') || lower.endsWith('.jpeg') || lower.endsWith('.png') || lower.endsWith('.webp')) {
          castMediaType = 'image';
        } else if (lower.endsWith('.mp3') || lower.endsWith('.flac') || lower.endsWith('.wav')) {
          castMediaType = 'audio';
        } else {
          castMediaType = 'video';
        }
      }
    } catch (err) {
      showToast(String(err));
    }
  }

  async function sendFileTo(target: 'phone' | 'tv') {
    if (!selectedFilePath.trim()) {
      await browseFile();
      if (!selectedFilePath.trim()) return;
    }
    sendingFile = true;
    showToast(`Sending to ${target === 'tv' ? 'Android TV' : 'Phone'}...`);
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
    showToast('Pairing window closed');
  }

  async function rotatePin() {
    await invoke<string>('rotate_pairing_pin');
    await refreshStatus();
    showToast('New 6-digit PIN generated');
  }

  function formatAuthCode(code?: string): string {
    if (!code) return '';
    const clean = code.replace(/\D/g, '');
    if (clean.length === 6) return `${clean.slice(0, 3)} ${clean.slice(3)}`;
    return code;
  }

  function effectiveFilesMode(peer: PairedPeer): FileConsentMode {
    return peer.permissions.files_mode ?? (peer.permissions.files ? 'allow' : 'deny');
  }

  function transferProgress(t: TransferSummary): number {
    if (t.size <= 0) return t.state === 'completed' ? 100 : 0;
    return Math.min(100, Math.round((t.bytes_transferred / t.size) * 100));
  }

  function isTransferInFlight(state: string): boolean {
    const s = state.toLowerCase();
    return s === 'pendingconsent' || s === 'accepted' || s === 'active';
  }

  async function resolvePendingPair(req: PendingPairInfo, approved: boolean) {
    const filesMode =
      req.default_permissions.files_mode ?? (req.default_permissions.files ? 'allow' : 'deny');
    await invoke<boolean>('approve_pending_pair', {
      deviceId: req.device_id,
      approved,
      input: req.default_permissions.input,
      clipboard: req.default_permissions.clipboard,
      files: filesMode !== 'deny',
      notifications: req.default_permissions.notifications ?? true,
      filesMode,
    });
    await refreshStatus();
    showToast(approved ? `Approved ${req.device_name}` : `Denied ${req.device_name}`);
  }

  async function revokePeer(peer: PairedPeer) {
    await invoke<boolean>('revoke_peer', { deviceId: peer.device_id });
    await refreshStatus();
    showToast(`Revoked ${peer.device_name}`);
  }

  async function togglePeerPerm(
    peer: PairedPeer,
    perm:
      | 'input'
      | 'clipboard'
      | 'files'
      | 'notifications'
      | 'screen'
      | 'camera'
      | 'mic'
      | 'audio'
      | 'storage'
      | 'quick_actions'
  ) {
    const currentFilesMode = effectiveFilesMode(peer);
    let nextInput = peer.permissions.input;
    let nextClipboard = peer.permissions.clipboard;
    let nextNotif = peer.permissions.notifications ?? true;
    let nextFilesMode: FileConsentMode = currentFilesMode;
    let nextScreen = peer.permissions.screen ?? false;
    let nextCamera = peer.permissions.camera ?? false;
    let nextMic = peer.permissions.mic ?? false;
    let nextAudio = peer.permissions.audio ?? false;
    let nextStorage = peer.permissions.storage ?? false;
    let nextQuickActions = peer.permissions.quick_actions ?? false;

    if (perm === 'input') nextInput = !nextInput;
    else if (perm === 'clipboard') nextClipboard = !nextClipboard;
    else if (perm === 'notifications') nextNotif = !nextNotif;
    else if (perm === 'screen') nextScreen = !nextScreen;
    else if (perm === 'camera') nextCamera = !nextCamera;
    else if (perm === 'mic') nextMic = !nextMic;
    else if (perm === 'audio') nextAudio = !nextAudio;
    else if (perm === 'storage') nextStorage = !nextStorage;
    else if (perm === 'quick_actions') nextQuickActions = !nextQuickActions;
    else if (perm === 'files') {
      nextFilesMode =
        currentFilesMode === 'deny'
          ? 'ask'
          : currentFilesMode === 'ask'
            ? 'allow'
            : 'deny';
    }

    await invoke('update_peer_permissions', {
      deviceId: peer.device_id,
      input: nextInput,
      clipboard: nextClipboard,
      files: nextFilesMode !== 'deny',
      notifications: nextNotif,
      filesMode: nextFilesMode,
      screen: nextScreen,
      camera: nextCamera,
      mic: nextMic,
      audio: nextAudio,
      storage: nextStorage,
      quickActions: nextQuickActions,
    });
    await refreshStatus();
  }

  async function setPeerFilesMode(peer: PairedPeer, mode: FileConsentMode) {
    await invoke('update_peer_permissions', {
      deviceId: peer.device_id,
      input: peer.permissions.input,
      clipboard: peer.permissions.clipboard,
      files: mode !== 'deny',
      notifications: peer.permissions.notifications ?? true,
      filesMode: mode,
    });
    await refreshStatus();
  }

  async function resolveTransferPrompt(prompt: PendingTransferPrompt, approved: boolean) {
    await invoke<boolean>('resolve_transfer_prompt', {
      transferId: prompt.transfer_id,
      approved,
    });
    await refreshStatus();
    showToast(approved ? `Accepted ${prompt.name}` : `Declined ${prompt.name}`);
  }

  async function cancelTransfer(transferId: string) {
    await invoke<boolean>('cancel_transfer', { transferId });
    await refreshStatus();
    showToast('Transfer cancelled');
  }

  async function copyPairingUri() {
    if (!status?.pairing_uri) return;
    await navigator.clipboard.writeText(status.pairing_uri);
    copiedUri = true;
    showToast('Pair link copied');
    setTimeout(() => (copiedUri = false), 2000);
  }

  async function clearNotifications() {
    await invoke('clear_notifications');
    await refreshStatus();
  }

  async function sendQuickReply(notificationId: string) {
    const text = (replyDrafts[notificationId] ?? '').trim();
    if (!text) return;
    try {
      await invoke('reply_notification', { notificationId, replyText: text });
      replyDrafts = { ...replyDrafts, [notificationId]: '' };
      await refreshStatus();
      showToast('Reply sent via Phone');
    } catch (err) {
      showToast(String(err));
    }
  }

  async function dismissNotif(notificationId: string) {
    try {
      await invoke('dismiss_notification', { notificationId });
      await refreshStatus();
    } catch (err) {
      showToast(String(err));
    }
  }

  async function sendHandoffLink() {
    const url = handoffUrlInput.trim();
    if (!url) return;
    try {
      await invoke('send_handoff_url', { url, title: null });
      handoffUrlInput = '';
      showToast('Link pushed to Phone');
    } catch (err) {
      showToast(String(err));
    }
  }

  async function openHandoff(url: string) {
    try {
      await invoke('open_handoff_url', { url });
    } catch (err) {
      showToast(String(err));
    }
  }

  async function controlMedia(action: string) {
    try {
      await invoke('control_pc_media', { action, volume: null });
      await refreshStatus();
    } catch (err) {
      showToast(String(err));
    }
  }

  async function toggleAudioSink() {
    try {
      if (status?.audio_sink?.active) {
        await invoke('stop_audio_sink');
        showToast('PipeWire audio sink stopped');
      } else {
        await invoke('start_audio_sink', { target: audioTarget });
        showToast(`Created "Ecosystem_Audio" sink -> ${audioTarget === 'tv' ? 'Android TV' : 'Phone'}`);
      }
      await refreshStatus();
    } catch (err) {
      showToast(String(err));
    }
  }

  async function toggleCamera() {
    try {
      if (status?.camera?.active) {
        await invoke('stop_continuity_camera');
        cameraPreview = '';
        showToast('Continuity Camera stopped');
      } else {
        await invoke('start_continuity_camera', { facing: status?.camera?.facing ?? 'back' });
        showToast('Requested Continuity Camera from Phone');
      }
      await refreshStatus();
    } catch (err) {
      showToast(String(err));
    }
  }

  async function flipCameraLens() {
    await invoke('switch_camera_lens');
    await refreshStatus();
  }

  async function toggleMic() {
    try {
      if (status?.mic?.active) {
        await invoke('stop_continuity_mic');
        showToast('Continuity Mic stopped');
      } else {
        await invoke('start_continuity_mic');
        showToast('Created "Ecosystem_Mic" virtual microphone — requesting Phone mic');
      }
      await refreshStatus();
    } catch (err) {
      showToast(String(err));
    }
  }

  async function toggleSidecarDisplay() {
    if (status?.display_stream?.active) {
      await invoke('stop_display_stream');
      showToast('Sidecar display stream stopped');
    } else {
      await invoke('start_display_stream', { fps: 60, quality: 76 });
      showToast('Sidecar 60 fps display streaming — open Sidecar Display on Phone');
    }
    await refreshStatus();
  }

  async function engageUniversalControl(el?: HTMLElement) {
    ucPointerLocked = true;
    el?.focus();
    await invoke('set_universal_control', { active: true, target: ucTarget, edge: ucEdge });
    await invoke('universal_control_set_pos', { x: ucCursorX, y: ucCursorY });
    await refreshStatus();
  }

  async function releaseUniversalControl() {
    ucPointerLocked = false;
    ucDragStart = null;
    await invoke('set_universal_control', { active: false, target: ucTarget, edge: ucEdge });
    await refreshStatus();
  }

  function mapUcCoords(e: MouseEvent): { x: number; y: number } {
    const el = e.currentTarget as HTMLElement;
    const rect = el.getBoundingClientRect();
    const x = Math.max(0, Math.min(1, (e.clientX - rect.left) / Math.max(1, rect.width)));
    const y = Math.max(0, Math.min(1, (e.clientY - rect.top) / Math.max(1, rect.height)));
    return { x, y };
  }

  function onUcMouseMove(e: MouseEvent) {
    if (!ucPointerLocked) return;
    const { x, y } = mapUcCoords(e);
    ucCursorX = x;
    ucCursorY = y;
    const now = performance.now();
    if (now - ucLastMoveMs < 16) return; // 60 Hz smooth throttle
    ucLastMoveMs = now;
    invoke('universal_control_set_pos', { x, y }).catch(() => {});
  }

  async function onUcMouseDown(e: MouseEvent) {
    const el = e.currentTarget as HTMLElement;
    if (!ucPointerLocked) {
      const { x, y } = mapUcCoords(e);
      ucCursorX = x;
      ucCursorY = y;
      await engageUniversalControl(el);
      return;
    }
    e.preventDefault();
    el.focus();
    if (e.button === 2) {
      await invoke('send_device_key', { target: ucTarget, key: 'Back' });
      return;
    }
    const { x, y } = mapUcCoords(e);
    ucCursorX = x;
    ucCursorY = y;
    ucDragStart = { x, y, clientX: e.clientX, clientY: e.clientY };
    await invoke('universal_control_set_pos', { x, y });
  }

  async function onUcMouseUp(e: MouseEvent) {
    if (!ucPointerLocked || !ucDragStart) return;
    const start = ucDragStart;
    ucDragStart = null;
    const { x, y } = mapUcCoords(e);
    ucCursorX = x;
    ucCursorY = y;
    const dist = Math.hypot(e.clientX - start.clientX, e.clientY - start.clientY);
    const dev = adbTargets.find((d) => d.target === ucTarget);
    const w = dev?.width ?? (ucTarget === 'tv' ? 1920 : 1080);
    const h = dev?.height ?? (ucTarget === 'tv' ? 1080 : 2400);
    if (dist < 12) {
      await invoke('universal_control_set_pos', { x, y });
      await invoke('universal_control_click', { width: w, height: h });
    } else {
      await invoke('universal_control_swipe', {
        x1: start.x,
        y1: start.y,
        x2: x,
        y2: y,
        durationMs: 220,
        width: w,
        height: h,
      });
    }
  }

  async function onUcWheel(e: WheelEvent) {
    if (!ucPointerLocked) return;
    e.preventDefault();
    const dev = adbTargets.find((d) => d.target === ucTarget);
    const w = dev?.width ?? (ucTarget === 'tv' ? 1920 : 1080);
    const h = dev?.height ?? (ucTarget === 'tv' ? 1080 : 2400);
    const dy = e.deltaY > 0 ? -0.18 : 0.18;
    const y2 = Math.max(0.05, Math.min(0.95, ucCursorY + dy));
    await invoke('universal_control_swipe', {
      x1: ucCursorX,
      y1: ucCursorY,
      x2: ucCursorX,
      y2,
      durationMs: 160,
      width: w,
      height: h,
    });
  }

  async function onUcKeyDown(e: KeyboardEvent) {
    if (!ucPointerLocked) return;
    if (e.key === 'Escape') {
      await releaseUniversalControl();
      return;
    }
    e.preventDefault();
    if (e.key === 'Enter') {
      await invoke('send_device_key', { target: ucTarget, key: 'DpadCenter' });
    } else if (e.key === 'Backspace') {
      await invoke('send_device_key', { target: ucTarget, key: 'Back' });
    } else if (e.key === 'Home') {
      await invoke('send_device_key', { target: ucTarget, key: 'Home' });
    } else if (e.key.length === 1) {
      await invoke('send_device_text', { target: ucTarget, text: e.key });
    }
  }

  async function openFolder() {
    await invoke('open_received_folder');
  }

  async function toggleAutostart() {
    try {
      const next = !(status?.autostart_enabled ?? false);
      await invoke<boolean>('set_autostart_enabled', { enabled: next });
      await refreshStatus();
      showToast(next ? 'Autostart on KDE login enabled' : 'Autostart disabled');
    } catch (err) {
      showToast(String(err));
    }
  }

  async function toggleRingDevice(target: 'phone' | 'tv') {
    try {
      if (ringingTarget === target) {
        await invoke('ring_device', { target, action: 'stop' });
        ringingTarget = null;
        showToast(`Stopped ringing ${target === 'tv' ? 'Android TV' : 'Phone'}`);
      } else {
        await invoke('ring_device', { target, action: 'ring' });
        ringingTarget = target;
        showToast(`Ringing ${target === 'tv' ? 'Android TV' : 'Phone'} (alarm volume)`);
      }
    } catch (err) {
      showToast(String(err));
    }
  }

  async function captureFromPhone(mode: 'photo' | 'document') {
    try {
      await invoke('request_phone_capture', { mode, facing: 'back' });
      showToast(
        mode === 'document'
          ? 'Scanning document from Phone — will copy to clipboard & Downloads'
          : 'Capturing photo from Phone — will copy to clipboard & Downloads'
      );
    } catch (err) {
      showToast(String(err));
    }
  }

  async function runQuickAction(target: 'phone' | 'tv', action: string, label: string) {
    try {
      await invoke('send_device_quick_action', { target, action });
      showToast(`${label} sent to ${target === 'tv' ? 'Android TV' : 'Phone'}`);
    } catch (err) {
      showToast(String(err));
    }
  }

  async function browsePhoneFolder(folder: 'camera' | 'screenshots' | 'downloads' | 'documents') {
    storageFolder = folder;
    loadingStorage = true;
    try {
      await invoke('request_phone_storage_list', { folder, limit: 40 });
      setTimeout(async () => {
        await refreshStatus();
        loadingStorage = false;
      }, 650);
    } catch (err) {
      loadingStorage = false;
      showToast(String(err));
    }
  }

  async function pullFromPhone(folder: string, relPath: string) {
    try {
      await invoke('pull_phone_storage_file', { folder, relPath });
      showToast(`Pulling ${relPath} over AEAD encrypted channel...`);
    } catch (err) {
      showToast(String(err));
    }
  }

  async function checkUpdates() {
    checkingUpdates = true;
    try {
      updateInfo = await invoke<UpdateCheckResult>('check_for_updates');
      showToast(
        updateInfo.update_available
          ? `Update v${updateInfo.latest_version} available!`
          : `Ecosystem v${updateInfo.current_version} is up to date`
      );
    } catch (err) {
      showToast(String(err));
    } finally {
      checkingUpdates = false;
    }
  }

  async function installKdeLauncher() {
    try {
      const path = await invoke<string>('install_kde_launcher');
      showToast(`Installed KDE App Launcher (${path})`);
    } catch (err) {
      showToast(String(err));
    }
  }

  async function runDoctor() {
    runningDoctor = true;
    try {
      doctorReport = await invoke<DoctorReport>('run_ecosystem_doctor');
    } catch (err) {
      showToast(String(err));
    } finally {
      runningDoctor = false;
    }
  }

  async function copyFixCommand(cmd: string) {
    await navigator.clipboard.writeText(cmd);
    showToast(`Copied fix command: ${cmd}`);
  }

  async function syncTrustCircle() {
    try {
      await invoke('sync_trust_circle');
      await refreshStatus();
      showToast('Broadcasted signed Trust Circle & CRL to connected peers');
    } catch (err) {
      showToast(String(err));
    }
  }

  async function sendDroppedFiles(target: 'phone' | 'tv' | 'cast') {
    const files = [...droppedPaths];
    droppedPaths = [];
    if (files.length === 0) return;
    if (target === 'cast') {
      await castFile(files[0]);
      return;
    }
    sendingFile = true;
    try {
      for (const path of files) {
        await invoke<string>('send_file_to_device', { target, filePath: path });
      }
      showToast(
        `Sent ${files.length} file${files.length > 1 ? 's' : ''} to ${target === 'tv' ? 'Android TV' : 'Phone'}`
      );
    } catch (err) {
      showToast(`Quick Drop failed: ${err}`);
    } finally {
      sendingFile = false;
    }
  }

  onMount(() => {
    refreshStatus();
    const timer = setInterval(refreshStatus, 1500);
    const camTimer = setInterval(async () => {
      if (activeTab === 'studio' && status?.camera?.active) {
        try {
          const snap = await invoke<string | null>('get_camera_preview');
          if (snap) cameraPreview = snap;
        } catch {
          // ignore
        }
      }
    }, 120);
    const onGlobalKey = (e: KeyboardEvent) => {
      if (e.ctrlKey && e.shiftKey && e.key.toLowerCase() === 'u') {
        e.preventDefault();
        if (ucPointerLocked) {
          releaseUniversalControl();
        } else {
          activeTab = 'studio';
          setTimeout(() => {
            const pad = document.querySelector('.uc-pad') as HTMLElement | null;
            if (pad) {
              pad.focus();
              engageUniversalControl(pad);
            }
          }, 40);
        }
      }
    };
    window.addEventListener('keydown', onGlobalKey);
    let unlistenDrop: (() => void) | null = null;
    getCurrentWebview()
      .onDragDropEvent((event) => {
        if (event.payload.type === 'enter' || event.payload.type === 'over') {
          dragHovering = true;
        } else if (event.payload.type === 'drop') {
          dragHovering = false;
          if (event.payload.paths && event.payload.paths.length > 0) {
            droppedPaths = event.payload.paths;
          }
        } else {
          dragHovering = false;
        }
      })
      .then((fn) => {
        unlistenDrop = fn;
      })
      .catch(() => {});
    return () => {
      clearInterval(timer);
      clearInterval(camTimer);
      window.removeEventListener('keydown', onGlobalKey);
      if (unlistenDrop) unlistenDrop();
    };
  });
</script>

<div class="shell">
  <!-- Material 3 Expressive Navigation Rail -->
  <nav class="rail" aria-label="Main">
    <button class="rail-item" class:active={activeTab === 'hub'} onclick={() => (activeTab = 'hub')}>
      <span class="rail-pill">
        <svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M3 11l9-8 9 8v9a1 1 0 0 1-1 1h-5v-6H9v6H4a1 1 0 0 1-1-1z" />
        </svg>
      </span>
      <span>Hub</span>
    </button>

    <button class="rail-item" class:active={activeTab === 'control'} onclick={() => (activeTab = 'control')}>
      <span class="rail-pill">
        <svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <rect x="3" y="5" width="18" height="14" rx="3" />
          <path d="M3 15h18" />
        </svg>
      </span>
      <span>Control</span>
    </button>

    <button class="rail-item" class:active={activeTab === 'studio'} onclick={() => (activeTab = 'studio')}>
      <span class="rail-pill">
        <svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M15 10l4.553-2.276A1 1 0 0 1 21 8.618v6.764a1 1 0 0 1-1.447.894L15 14v-4z" />
          <rect x="3" y="6" width="12" height="12" rx="2.5" />
        </svg>
      </span>
      <span>Studio</span>
    </button>

    <button class="rail-item" class:active={activeTab === 'files'} onclick={() => (activeTab = 'files')}>
      <span class="rail-pill">
        <svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" />
        </svg>
        {#if (status?.pending_transfers?.length ?? 0) > 0}
          <span class="rail-badge">{status?.pending_transfers?.length}</span>
        {/if}
      </span>
      <span>Files</span>
    </button>

    <button class="rail-item" class:active={activeTab === 'security'} onclick={() => (activeTab = 'security')}>
      <span class="rail-pill">
        <svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M12 3l8 3v6c0 5-3.5 8-8 9-4.5-1-8-4-8-9V6z" />
        </svg>
      </span>
      <span>Security</span>
    </button>
  </nav>

  <!-- Main Workspace -->
  <main class="workspace">
    {#if activeTab === 'hub'}
      <header class="hero">
        <div>
          <div class="eyebrow">ECOSYSTEM</div>
          <h1>{activeDeviceCount()} devices,<br />one flow</h1>
        </div>
        <div class="hero-actions">
          <button
            class="btn-secondary-xl"
            onclick={() => {
              const p = selectedPeer();
              if (p) revokePeer(p);
              else activeTab = 'security';
            }}
          >
            Revoke device
          </button>
          <button class="btn-primary-xl" onclick={enablePairingMode}>
            Pair new device
          </button>
        </div>
      </header>

      <!-- 3 Expressive Device Cards with Organic Blobs -->
      <section class="device-grid">
        <div class="device-card card-indigo">
          <div class="blob blob-pc">
            <svg width="34" height="34" viewBox="0 0 24 24" fill="none" stroke="#0A0C6B" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
              <rect x="3" y="4" width="18" height="12" rx="2" />
              <path d="M8 20h8M12 16v4" />
            </svg>
          </div>
          <div class="device-title">This PC</div>
          <div class="device-sub">Hub · v{status?.app_version ?? '1.1.0'} · FP {formatFp(status?.fingerprint)}</div>
          <div class="device-badge badge-indigo">
            {status?.input_ready ? 'Hosting · libei' : 'Hosting'}
          </div>
        </div>

        <div
          class="device-card card-coral"
          class:selected-card={selectedPeerType === 'phone'}
          role="button"
          tabindex="0"
          onclick={() => (selectedPeerType = 'phone')}
          onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') selectedPeerType = 'phone'; }}
        >
          <div class="blob blob-phone">
            <svg width="34" height="34" viewBox="0 0 24 24" fill="none" stroke="#fff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
              <rect x="7" y="2" width="10" height="20" rx="2.5" />
              <path d="M11 18h2" />
            </svg>
          </div>
          <div class="device-title">{pairedPhone()?.device_name ?? phoneDevice()?.model ?? 'Phone'}</div>
          <div class="device-sub coral-muted">
            {pairedPhone()
              ? `Encrypted · AEAD${pairedPhone()?.app_version ? ` · v${pairedPhone()?.app_version}` : ''}`
              : phoneDevice()
                ? 'ADB ready · Pair to link'
                : 'Waiting on LAN'}
          </div>
          {#if telemetryFor('phone')}
            <div class="telemetry-line">{formatTelemetry(telemetryFor('phone'))}</div>
          {/if}
          <div class="card-badge-row">
            <div class="device-badge badge-white-coral">
              {pairedPhone() || phoneDevice() ? 'Connected' : 'Standby'}
            </div>
            {#if pairedPhone()}
              <button
                class="ring-pill"
                onclick={(e) => { e.stopPropagation(); toggleRingDevice('phone'); }}
              >
                {ringingTarget === 'phone' ? 'Stop Ring' : 'Find / Ring'}
              </button>
            {/if}
          </div>
          {#if pairedPhone()}
            <div class="quick-actions-row">
              <button class="qa-chip" onclick={(e) => { e.stopPropagation(); runQuickAction('phone', 'toggle_flashlight', 'Flashlight'); }}>Torch</button>
              <button class="qa-chip" onclick={(e) => { e.stopPropagation(); runQuickAction('phone', 'toggle_dnd', 'DND'); }}>DND</button>
              <button class="qa-chip" onclick={(e) => { e.stopPropagation(); runQuickAction('phone', 'volume_down', 'Vol −'); }}>Vol −</button>
              <button class="qa-chip" onclick={(e) => { e.stopPropagation(); runQuickAction('phone', 'volume_up', 'Vol +'); }}>Vol +</button>
              <button class="qa-chip" onclick={(e) => { e.stopPropagation(); runQuickAction('phone', 'open_hotspot_settings', 'Hotspot'); }}>Hotspot</button>
            </div>
          {/if}
        </div>

        <div
          class="device-card card-teal"
          class:selected-card={selectedPeerType === 'tv'}
          role="button"
          tabindex="0"
          onclick={() => (selectedPeerType = 'tv')}
          onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') selectedPeerType = 'tv'; }}
        >
          <div class="blob blob-tv">
            <svg width="34" height="34" viewBox="0 0 24 24" fill="none" stroke="#fff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
              <rect x="2" y="6" width="20" height="13" rx="2" />
              <path d="M8 3l4 3 4-3" />
            </svg>
          </div>
          <div class="device-title">{pairedTv()?.device_name ?? tvDevice()?.model ?? 'Android TV'}</div>
          <div class="device-sub teal-muted">
            {pairedTv()
              ? `Encrypted · Direct P2P${pairedTv()?.app_version ? ` · v${pairedTv()?.app_version}` : ''}`
              : tvDevice()
                ? 'ADB ~2 ms ready'
                : 'Waiting on LAN'}
          </div>
          {#if telemetryFor('tv')}
            <div class="telemetry-line teal-muted">{formatTelemetry(telemetryFor('tv'))}</div>
          {/if}
          <div class="card-badge-row">
            <div class="device-badge badge-white-teal">
              {pairedTv() || tvDevice() ? 'Connected' : 'Standby'}
            </div>
            {#if pairedTv()}
              <button
                class="ring-pill"
                onclick={(e) => { e.stopPropagation(); toggleRingDevice('tv'); }}
              >
                {ringingTarget === 'tv' ? 'Stop Ping' : 'Ping TV'}
              </button>
            {/if}
          </div>
        </div>
      </section>

      <!-- Continuity Bar: Handoff URLs + Live MPRIS2 Media -->
      <section class="continuity-strip">
        <div class="surface-card continuity-card">
          <div class="card-top">
            <h3 style="margin: 0;">Handoff & Links</h3>
            {#if status?.recent_handoffs && status.recent_handoffs.length > 0 && status.recent_handoffs[0].url}
              <button
                class="btn-teal-sm"
                onclick={() => openHandoff(status!.recent_handoffs![0].url!)}
              >
                Open {status.recent_handoffs[0].title || 'Link from Phone'}
              </button>
            {/if}
          </div>
          <form class="text-send-row" onsubmit={(e) => { e.preventDefault(); sendHandoffLink(); }}>
            <input
              type="text"
              bind:value={handoffUrlInput}
              placeholder="Paste https:// link to continue on Phone..."
            />
            <button type="submit" class="btn-primary-sm">Send to Phone</button>
          </form>
        </div>

        {#if status?.current_media && status.current_media.status !== 'stopped'}
          <div class="surface-card continuity-card">
            <div class="card-top">
              <div style="min-width: 0;">
                <div class="eyebrow">NOW PLAYING · {status.current_media.player.toUpperCase()}</div>
                <strong class="media-title">{status.current_media.title}</strong>
                {#if status.current_media.artist}
                  <div class="file-meta">{status.current_media.artist}</div>
                {/if}
              </div>
              <div class="pill-row">
                <button class="btn-soft" onclick={() => controlMedia('previous')}>⏮</button>
                <button class="btn-primary-sm" onclick={() => controlMedia('play_pause')}>
                  {status.current_media.status === 'playing' ? 'Pause' : 'Play'}
                </button>
                <button class="btn-soft" onclick={() => controlMedia('next')}>⏭</button>
              </div>
            </div>
          </div>
        {/if}
      </section>

      <!-- Bottom Split: Per-Device Permissions + Interactive Pairing Window -->
      <section class="hub-bottom">
        <div class="surface-card">
          {#if selectedPeer()}
            {@const peer = selectedPeer()!}
            <h2>{peer.device_name} can…</h2>
            <div class="perm-row">
              <span>Control mouse and keyboard</span>
              <button
                role="switch"
                aria-checked={peer.permissions.input}
                aria-label="Allow input"
                class="m3-switch"
                class:on={peer.permissions.input}
                onclick={() => togglePeerPerm(peer, 'input')}
              >
                <span class="m3-thumb"></span>
              </button>
            </div>
            <div class="perm-row">
              <span>Sync clipboard</span>
              <button
                role="switch"
                aria-checked={peer.permissions.clipboard}
                aria-label="Allow clipboard"
                class="m3-switch"
                class:on={peer.permissions.clipboard}
                onclick={() => togglePeerPerm(peer, 'clipboard')}
              >
                <span class="m3-thumb"></span>
              </button>
            </div>
            <div class="perm-row">
              <span>Mirror phone notifications</span>
              <button
                role="switch"
                aria-checked={peer.permissions.notifications ?? true}
                aria-label="Allow notifications"
                class="m3-switch"
                class:on={peer.permissions.notifications ?? true}
                onclick={() => togglePeerPerm(peer, 'notifications')}
              >
                <span class="m3-thumb"></span>
              </button>
            </div>
            <div class="perm-row">
              <span>File transfers</span>
              <div class="mode-seg" role="group" aria-label="File transfer policy">
                {#each ['deny', 'ask', 'allow'] as mode}
                  <button
                    class="mode-btn"
                    class:active={effectiveFilesMode(peer) === mode}
                    onclick={() => setPeerFilesMode(peer, mode as FileConsentMode)}
                  >
                    {mode === 'deny' ? 'Deny' : mode === 'ask' ? 'Ask' : 'Allow'}
                  </button>
                {/each}
              </div>
            </div>
          {:else}
            <h2>Device permissions</h2>
            <p class="muted-copy">
              Pair your Phone or Android TV to control granular permissions for mouse/keyboard input, clipboard sync, and LAN file transfers.
            </p>
            <div class="perm-row dim">
              <span>Control mouse and keyboard</span>
              <span class="m3-switch"><span class="m3-thumb"></span></span>
            </div>
            <div class="perm-row dim">
              <span>Sync clipboard</span>
              <span class="m3-switch"><span class="m3-thumb"></span></span>
            </div>
          {/if}
        </div>

        <div class="coral-panel">
          {#if status && status.pending_pairs.length > 0}
            {@const req = status.pending_pairs[0]}
            <div class="coral-eyebrow">
              PAIRING CONFIRMATION{status.pairing_open ? ` · ${formatCountdown(status.pairing_remaining_secs)} LEFT` : ''}
            </div>
            <h2 class="coral-heading">
              {req.device_name} wants to pair.<br />Does it show this code?
            </h2>
            {#if req.auth_code}
              <div class="code-giant">{formatAuthCode(req.auth_code)}</div>
              <div class="coral-meta">Short Auth Code · FP {formatFp(req.fingerprint)}</div>
            {:else}
              <div class="code-giant">{formatFp(req.fingerprint)}</div>
            {/if}
            <div class="coral-actions">
              <button class="btn-coral-solid" onclick={() => resolvePendingPair(req, true)}>Approve</button>
              <button class="btn-coral-white" onclick={() => resolvePendingPair(req, false)}>Deny</button>
            </div>
          {:else if status?.pairing_open}
            <div class="coral-eyebrow">
              PAIRING WINDOW · {formatCountdown(status.pairing_remaining_secs)} LEFT
            </div>
            <div class="pair-open-grid">
              <div>
                <h2 class="coral-heading">Enter this PIN on<br />your Phone or TV</h2>
                <div class="code-giant">{status.pairing_pin}</div>
                <div class="coral-meta">
                  {status.ip}:{status.ws_port} · FP {formatFp(status.fingerprint)}
                </div>
              </div>
              {#if qrDataUrl}
                <div class="qr-pill">
                  <img src={qrDataUrl} alt="Pairing QR" width="120" height="120" />
                </div>
              {/if}
            </div>
            <div class="coral-actions">
              <button class="btn-coral-solid" onclick={copyPairingUri}>
                {copiedUri ? 'Copied!' : 'Copy Pair Link'}
              </button>
              <button class="btn-coral-white" onclick={disablePairingMode}>Close</button>
            </div>
          {:else}
            <div class="coral-eyebrow">PAIRING CLOSED BY DEFAULT</div>
            <h2 class="coral-heading">
              Ready to link a<br />new device?
            </h2>
            <p class="coral-body">
              Open a secure 2-minute pairing window with a fresh one-time PIN and SHA-256 fingerprint verification.
            </p>
            <div class="coral-actions">
              <button class="btn-coral-solid" onclick={enablePairingMode}>Open 2-min window</button>
            </div>
          {/if}
        </div>
      </section>

    {:else if activeTab === 'control'}
      <header class="sub-header">
        <div>
          <div class="eyebrow">REMOTE CONTROL</div>
          <h2>Control your devices</h2>
        </div>
        <div class="connected-seg">
          <button
            class="seg-left"
            class:seg-active={activeTarget === 'tv'}
            onclick={() => { activeTarget = 'tv'; screenSnap = ''; }}
          >Android TV</button>
          <button
            class="seg-right"
            class:seg-active={activeTarget === 'phone'}
            onclick={() => { activeTarget = 'phone'; screenSnap = ''; }}
          >Phone</button>
        </div>
      </header>

      <div class="control-layout">
        <div class="surface-card">
          <div class="card-top">
            <h3>{activeTarget === 'tv' ? (tvDevice()?.model ?? 'Android TV') : (phoneDevice()?.model ?? 'Pixel Phone')}</h3>
            <button class="btn-primary-sm" onclick={openMirror}>60fps Live Mirror</button>
          </div>

          <div class="dpad-cluster">
            <div></div>
            <button class="key-circle" onclick={() => sendKey('DpadUp')}>▲</button>
            <div></div>
            <button class="key-circle" onclick={() => sendKey('DpadLeft')}>◀</button>
            <button class="key-ok" onclick={() => sendKey('DpadCenter')}>OK</button>
            <button class="key-circle" onclick={() => sendKey('DpadRight')}>▶</button>
            <div></div>
            <button class="key-circle" onclick={() => sendKey('DpadDown')}>▼</button>
            <div></div>
          </div>

          <div class="pill-row">
            <button class="btn-soft" onclick={() => sendKey('Back')}>Back</button>
            <button class="btn-soft" onclick={() => sendKey('Home')}>Home</button>
            <button class="btn-soft" onclick={() => sendKey('MediaPlayPause')}>Play / Pause</button>
            <button class="btn-soft" onclick={() => sendKey('Menu')}>Menu</button>
            <button class="btn-soft" onclick={() => sendKey('Voice')}>Voice</button>
            <button class="btn-soft" onclick={() => sendKey('VolumeDown')}>Vol −</button>
            <button class="btn-soft" onclick={() => sendKey('VolumeUp')}>Vol +</button>
            <button class="btn-soft" onclick={() => sendKey('VolumeMute')}>Mute</button>
            {#if activeTarget === 'tv'}
              <button class="btn-soft" onclick={() => sendKey('ChannelDown')}>Ch −</button>
              <button class="btn-soft" onclick={() => sendKey('ChannelUp')}>Ch +</button>
              <button class="btn-soft" onclick={() => (showNumpad = !showNumpad)}>123</button>
            {:else}
              <button class="btn-soft" onclick={() => sendKey('Recents')}>Recents</button>
              <button class="btn-soft" onclick={() => sendKey('Notifications')}>Shade</button>
            {/if}
          </div>

          {#if showNumpad && activeTarget === 'tv'}
            <div class="numpad-grid">
              {#each ['1','2','3','4','5','6','7','8','9','0'] as n}
                <button class="btn-soft" onclick={() => sendKey(`Num${n}`)}>{n}</button>
              {/each}
            </div>
          {/if}

          <form class="text-send-row" onsubmit={(e) => { e.preventDefault(); sendText(); }}>
            <input
              type="text"
              bind:value={remoteText}
              placeholder={`Type directly on ${activeTarget === 'tv' ? 'Android TV' : 'Phone'}...`}
            />
            <button type="submit" class="btn-primary-sm">Send</button>
          </form>
        </div>

        <div class="right-col">
          <div class="surface-card">
            <div class="card-top">
              <h3>Quick Apps</h3>
            </div>
            <div class="apps-wrap">
              {#each activeTarget === 'tv' ? tvApps : phoneApps as app}
                <button
                  class="app-chip"
                  style={`background:${app.bg};color:${app.fg}`}
                  onclick={() => launchApp(app.pkg, app.name)}
                >{app.name}</button>
              {/each}
            </div>
          </div>

          <div class="surface-card">
            <div class="card-top">
              <h3>Interactive Preview</h3>
              <button class="btn-soft" onclick={refreshSnapshot} disabled={loadingSnap}>
                {loadingSnap ? 'Capturing...' : 'Refresh Screen'}
              </button>
            </div>
            {#if screenSnap}
              <img
                src={screenSnap}
                alt="Device Screen"
                class="preview-img"
                onpointerdown={onScreenPointerDown}
                onpointerup={onScreenPointerUp}
              />
            {:else}
              <p class="muted-copy">Click Refresh Screen to tap/swipe directly, or launch 60fps Live Mirror.</p>
            {/if}
          </div>
        </div>
      </div>

    {:else if activeTab === 'studio'}
      <header class="sub-header">
        <div>
          <div class="eyebrow">AUDIO, CAMERA & SIDECAR</div>
          <h2>Continuity Studio</h2>
        </div>
      </header>

      <div class="control-layout">
        <!-- PipeWire Virtual Audio Sink -->
        <div class="surface-card">
          <div class="card-top">
            <h3>PipeWire Audio Sink</h3>
            <span class="device-badge badge-indigo">
              {status?.audio_sink?.active ? 'Live · 48kHz PCM' : 'Idle'}
            </span>
          </div>
          <p class="muted-copy">
            Creates an <strong>Ecosystem_Audio</strong> output in KDE Plasma Sound settings and streams encrypted low-latency audio to your Phone or TV.
          </p>
          <div class="pill-row" style="margin-top: 8px; align-items: center;">
            <div class="mode-seg">
              <button class="mode-btn" class:active={audioTarget === 'phone'} onclick={() => (audioTarget = 'phone')}>Phone</button>
              <button class="mode-btn" class:active={audioTarget === 'tv'} onclick={() => (audioTarget = 'tv')}>Android TV</button>
            </div>
            <button
              class={status?.audio_sink?.active ? 'btn-coral-sm' : 'btn-primary-sm'}
              onclick={toggleAudioSink}
            >
              {status?.audio_sink?.active ? 'Stop Audio Sink' : 'Start Audio Sink'}
            </button>
          </div>
        </div>

        <!-- Continuity Microphone (PipeWire Virtual Mic) -->
        <div class="surface-card">
          <div class="card-top">
            <h3>Continuity Microphone</h3>
            <span class="device-badge badge-indigo">
              {status?.mic?.active ? `Live · ${status.mic.chunks_received} pkts` : 'Idle'}
            </span>
          </div>
          <p class="muted-copy">
            Creates an <strong>{status?.mic?.source_name ?? 'Ecosystem_Mic'}</strong> input in PipeWire and streams encrypted 48 kHz mono audio from your Phone mic to Zoom, Discord, or OBS.
          </p>
          <div class="pill-row" style="margin-top: 8px;">
            <button
              class={status?.mic?.active ? 'btn-coral-sm' : 'btn-primary-sm'}
              onclick={toggleMic}
            >
              {status?.mic?.active ? 'Stop Virtual Mic' : 'Start Phone Mic'}
            </button>
          </div>
        </div>

        <!-- Continuity Camera (v4l2loopback) -->
        <div class="surface-card">
          <div class="card-top">
            <h3>Continuity Camera</h3>
            <span class="device-badge badge-indigo">
              {status?.camera?.v4l2_ready ? status.camera.v4l2_device : 'Preview only'}
            </span>
          </div>
          <p class="muted-copy">
            {#if status?.camera?.v4l2_ready}
              Virtual webcam <strong>{status.camera.v4l2_device}</strong> ready for OBS, Zoom, and browsers ({status.camera.frames_received} frames · {status.camera.rotation ?? 0}°).
            {:else}
              Run <code>bash tools/linux/setup_v4l2loopback.sh</code> once to expose <code>/dev/video10</code> to OBS/Zoom/Browser.
            {/if}
          </p>
          <div class="pill-row" style="margin-top: 8px;">
            <button
              class={status?.camera?.active ? 'btn-coral-sm' : 'btn-primary-sm'}
              onclick={toggleCamera}
            >
              {status?.camera?.active ? 'Stop Webcam' : 'Start Phone Webcam'}
            </button>
            <button class="btn-soft" onclick={flipCameraLens}>
              Flip Lens ({status?.camera?.facing ?? 'back'})
            </button>
          </div>
          {#if cameraPreview}
            <div style="margin-top: 10px; overflow: hidden; border-radius: 16px; display: flex; justify-content: center; background: #141320;">
              <img
                src={cameraPreview}
                alt="Continuity Camera Live"
                class="preview-img"
                style={`transform: rotate(${status?.camera?.rotation ?? 0}deg)${status?.camera?.mirror ? ' scaleX(-1)' : ''}; max-height: 260px; object-fit: contain;`}
              />
            </div>
          {/if}
        </div>

        <!-- Universal Control (Edge-Hopping Cursor) -->
        <div class="surface-card">
          <div class="card-top">
            <h3>Universal Control</h3>
            <span class="device-badge badge-indigo">
              {ucPointerLocked ? `Controlling ${ucTarget.toUpperCase()}` : 'Ctrl+Shift+U'}
            </span>
          </div>
          <p class="muted-copy">
            Capture your PC mouse & keyboard to drive your Phone or Android TV seamlessly with a live floating cursor on Phone. Press <strong>Ctrl+Shift+U</strong> anywhere or <strong>Esc</strong> to return.
          </p>
          <div class="pill-row" style="margin-top: 6px; align-items: center;">
            <div class="mode-seg">
              <button class="mode-btn" class:active={ucTarget === 'phone'} onclick={() => (ucTarget = 'phone')}>Phone</button>
              <button class="mode-btn" class:active={ucTarget === 'tv'} onclick={() => (ucTarget = 'tv')}>TV</button>
            </div>
            {#if ucPointerLocked}
              <button class="btn-coral-sm" onclick={releaseUniversalControl}>Stop (Esc)</button>
              <button class="btn-soft" onclick={() => invoke('send_device_key', { target: ucTarget, key: 'Home' })}>Home</button>
              <button class="btn-soft" onclick={() => invoke('send_device_key', { target: ucTarget, key: 'Back' })}>Back</button>
            {:else}
              <button class="btn-primary-sm" onclick={() => engageUniversalControl()}>Start Cursor</button>
            {/if}
          </div>
          <!-- svelte-ignore a11y_no_noninteractive_tabindex a11y_no_noninteractive_element_interactions -->
          <div
            class="uc-pad"
            class:locked={ucPointerLocked}
            tabindex="0"
            role="application"
            aria-label="Universal Control Capture Pad"
            onmousemove={onUcMouseMove}
            onmousedown={onUcMouseDown}
            onmouseup={onUcMouseUp}
            onwheel={onUcWheel}
            oncontextmenu={(e) => e.preventDefault()}
            onkeydown={onUcKeyDown}
          >
            {#if ucPointerLocked}
              <div
                class="uc-dot"
                style={`left: ${ucCursorX * 100}%; top: ${ucCursorY * 100}%;`}
              ></div>
              <strong>Live Cursor on {ucTarget === 'tv' ? 'Android TV' : 'Phone'}</strong>
              <span>Move = Pointer · Click = Tap · Drag = Swipe · Right-Click = Back · Wheel = Scroll · Esc = Stop</span>
            {:else}
              <strong>Click pad or Start Cursor to control {ucTarget === 'tv' ? 'Android TV' : 'Phone'}</strong>
              <span>1:1 direct pointer mapping · Works over Wi-Fi Accessibility & ADB</span>
            {/if}
          </div>
        </div>

        <!-- Sidecar / Second Screen Display Mirror -->
        <div class="surface-card">
          <div class="card-top">
            <h3>Sidecar Display</h3>
            <span class="device-badge badge-indigo">
              {status?.display_stream?.active
                ? `Live · ${status.display_stream.fps} fps · ${status.display_stream.backend ?? 'pipewire'}`
                : status?.display_stream?.hw_encoder
                  ? `60 fps · HW ${status.display_stream.hw_encoder}`
                  : 'Standby · 60 fps'}
            </span>
          </div>
          <p class="muted-copy">
            Stream your KDE Plasma desktop over the encrypted LAN channel via XDG Portal PipeWire ScreenCast (with Spectacle fallback) and control it with direct touch gestures.
          </p>
          <div class="pill-row" style="margin-top: 10px;">
            <button
              class={status?.display_stream?.active ? 'btn-coral-sm' : 'btn-teal-sm'}
              onclick={toggleSidecarDisplay}
            >
              {status?.display_stream?.active ? 'Stop Sidecar Stream' : 'Start Sidecar Stream'}
            </button>
          </div>
        </div>

        <!-- Continuity Photo & Document Capture -->
        <div class="surface-card">
          <div class="card-top">
            <h3>Import from Phone</h3>
            <span class="device-badge badge-indigo">Clipboard + Downloads</span>
          </div>
          <p class="muted-copy">
            Trigger your Phone camera from PC to snap an upright photo or high-contrast document scan — lands straight in your Linux clipboard and <code>~/Downloads/Ecosystem</code>.
          </p>
          <div class="pill-row" style="margin-top: 10px;">
            <button class="btn-primary-sm" onclick={() => captureFromPhone('photo')}>
              Take Photo from Phone
            </button>
            <button class="btn-teal-sm" onclick={() => captureFromPhone('document')}>
              Scan Document
            </button>
            {#if status?.last_capture_path}
              <button class="btn-soft" onclick={openFolder}>Open Captures</button>
            {/if}
          </div>
        </div>
      </div>

    {:else if activeTab === 'files'}
      <header class="sub-header">
        <div>
          <div class="eyebrow">LAN FILE DROP & CAST</div>
          <h2>Files & media</h2>
        </div>
        <button class="btn-secondary-xl" onclick={openFolder}>Open Downloads</button>
      </header>

      <div class="surface-card">
        <div class="file-drop-row">
          <input
            type="text"
            bind:value={selectedFilePath}
            placeholder="Pick any file to send or cast over local Wi-Fi..."
          />
          <button class="btn-soft" onclick={browseFile}>Browse</button>
          <select bind:value={castMediaType} class="media-select">
            <option value="video">Video</option>
            <option value="audio">Audio</option>
            <option value="image">Image</option>
          </select>
        </div>
        <div class="pill-row" style="margin-top: 14px;">
          <button class="btn-primary-sm" disabled={sendingFile} onclick={() => sendFileTo('phone')}>Send to Phone</button>
          <button class="btn-coral-sm" disabled={sendingFile} onclick={() => sendFileTo('tv')}>Send to TV</button>
          <button class="btn-teal-sm" onclick={() => castFile()}>Cast to TV</button>
        </div>
      </div>

      {#if status?.pending_transfers && status.pending_transfers.length > 0}
        <div class="coral-panel transfer-prompt-panel">
          <div class="coral-eyebrow">INCOMING ENCRYPTED TRANSFER</div>
          {#each status.pending_transfers as prompt}
            <div class="prompt-row">
              <div>
                <h3 style="margin: 0;">{prompt.name}</h3>
                <div class="coral-meta">
                  {formatBytes(prompt.size)} · from {prompt.peer_device_id}
                </div>
              </div>
              <div class="pill-row">
                <button class="btn-coral-sm" onclick={() => resolveTransferPrompt(prompt, true)}>
                  Accept
                </button>
                <button class="btn-soft" onclick={() => resolveTransferPrompt(prompt, false)}>
                  Decline
                </button>
              </div>
            </div>
          {/each}
        </div>
      {/if}

      {#if status?.active_transfers && status.active_transfers.length > 0}
        <div class="surface-card">
          <h3>Encrypted Transfers ({status.active_transfers.length})</h3>
          <div class="files-list">
            {#each status.active_transfers as t}
              <div class="transfer-item">
                <div class="transfer-head">
                  <div>
                    <strong>{t.name}</strong>
                    <div class="file-meta">
                      {formatBytes(t.bytes_transferred)} / {formatBytes(t.size)} · {t.state.toUpperCase()}
                    </div>
                  </div>
                  <div class="pill-row">
                    {#if isTransferInFlight(t.state)}
                      <button class="btn-revoke-pill" onclick={() => cancelTransfer(t.transfer_id)}>
                        Cancel
                      </button>
                    {:else if t.state.toLowerCase() === 'completed'}
                      <button class="btn-soft" onclick={openFolder}>Open</button>
                    {/if}
                  </div>
                </div>
                <div class="progress-track">
                  <div
                    class="progress-fill"
                    class:done={t.state.toLowerCase() === 'completed'}
                    style={`width: ${transferProgress(t)}%`}
                  ></div>
                </div>
              </div>
            {/each}
          </div>
        </div>
      {/if}

      <div class="surface-card">
        <div class="card-top">
          <h3>Wireless Phone Storage Browser</h3>
          <button class="btn-soft" disabled={loadingStorage} onclick={() => browsePhoneFolder(storageFolder)}>
            {loadingStorage ? 'Loading...' : 'Refresh Phone'}
          </button>
        </div>
        <div class="pill-row" style="margin-bottom: 12px;">
          {#each ['camera', 'screenshots', 'downloads', 'documents'] as folder}
            <button
              class={storageFolder === folder ? 'btn-primary-sm' : 'btn-soft'}
              onclick={() => browsePhoneFolder(folder as 'camera' | 'screenshots' | 'downloads' | 'documents')}
            >
              {folder[0].toUpperCase() + folder.slice(1)}
            </button>
          {/each}
        </div>
        {#if status?.phone_storage?.error}
          <p class="muted-copy">{status.phone_storage.error}</p>
        {:else if status?.phone_storage && status.phone_storage.entries.length > 0}
          <div class="files-list">
            {#each status.phone_storage.entries as entry}
              <div class="file-item">
                <div>
                  <strong>{entry.name}</strong>
                  <div class="file-meta">{formatBytes(entry.size_bytes)} · {status.phone_storage.folder}</div>
                </div>
                <button
                  class="btn-teal-sm"
                  onclick={() => pullFromPhone(status!.phone_storage!.folder, entry.rel_path)}
                >
                  Pull (Encrypted)
                </button>
              </div>
            {/each}
          </div>
        {:else}
          <p class="muted-copy">Pick a folder above to browse your Phone's DCIM/Camera, Screenshots, Downloads, or Documents wirelessly over AEAD.</p>
        {/if}
      </div>

      <div class="surface-card">
        <h3>Shared & Received Files ({receivedFiles.length})</h3>
        {#if receivedFiles.length === 0}
          <p class="muted-copy">Files sent from your Phone appear here automatically.</p>
        {:else}
          <div class="files-list">
            {#each receivedFiles as f}
              <div class="file-item">
                <div>
                  <strong>{f.name}</strong>
                  <div class="file-meta">{formatBytes(f.size_bytes)}</div>
                </div>
                <div class="pill-row">
                  <button class="btn-soft" onclick={() => { selectedFilePath = f.path; sendFileTo('tv'); }}>Send to TV</button>
                  <button class="btn-soft" onclick={() => castFile(f.path)}>Cast</button>
                </div>
              </div>
            {/each}
          </div>
        {/if}
      </div>

    {:else}
      <header class="sub-header">
        <div>
          <div class="eyebrow">ENCRYPTION & ACCESS</div>
          <h2>Security & alerts</h2>
          <div class="file-meta" style="margin-top: 4px;">
            Identity Keyring: <strong>{status?.keyring_backend ?? 'file-0600'}</strong> · FP {formatFp(status?.fingerprint)}
          </div>
        </div>
        {#if status?.pairing_open}
          <button class="btn-coral-sm" onclick={disablePairingMode}>
            Close Pairing ({formatCountdown(status.pairing_remaining_secs)})
          </button>
        {:else}
          <button class="btn-primary-xl" onclick={enablePairingMode}>Enable Pairing (2 min)</button>
        {/if}
      </header>

      <div class="surface-card" style="display: flex; justify-content: space-between; align-items: center; gap: 16px;">
        <div>
          <h3 style="margin: 0 0 4px;">Start automatically on KDE login</h3>
          <div class="file-meta">
            Runs Ecosystem Hub in your KDE System Tray (<code>~/.config/autostart/ecosystem-pc.desktop</code>) so Continuity stays ready in the background.
          </div>
        </div>
        <button
          role="switch"
          aria-checked={status?.autostart_enabled ?? false}
          aria-label="Autostart on KDE login"
          class="m3-switch"
          class:on={status?.autostart_enabled ?? false}
          onclick={toggleAutostart}
        >
          <span class="m3-thumb"></span>
        </button>
      </div>

      <div class="surface-card" style="display: flex; justify-content: space-between; align-items: center; gap: 16px; flex-wrap: wrap;">
        <div>
          <h3 style="margin: 0 0 4px;">KDE Plasma Integration & Updates</h3>
          <div class="file-meta">
            {#if updateInfo}
              Current v{updateInfo.current_version} · Latest GitHub Release v{updateInfo.latest_version}
              {updateInfo.update_available ? ' (Update available!)' : ' (Up to date)'}
            {:else}
              Ecosystem v{status?.app_version ?? '1.0.0'} · Install native KDE Application Launcher entry or check GitHub Releases.
            {/if}
          </div>
        </div>
        <div class="pill-row">
          <button class="btn-soft" onclick={installKdeLauncher}>Install KDE Launcher</button>
          <button class="btn-primary-sm" disabled={checkingUpdates} onclick={checkUpdates}>
            {checkingUpdates ? 'Checking...' : 'Check for Updates'}
          </button>
          {#if updateInfo?.update_available}
            <button class="btn-teal-sm" onclick={() => openHandoff(updateInfo!.release_url)}>
              Open Release
            </button>
          {/if}
        </div>
      </div>

      <div class="surface-card" style="display: flex; justify-content: space-between; align-items: center; gap: 16px; flex-wrap: wrap;">
        <div>
          <h3 style="margin: 0 0 4px;">Trust Circle (Root-Signed Certificates & Gossip CRL)</h3>
          <div class="file-meta">
            {#if status?.trust_circle}
              ID: <code>{status.trust_circle.circle_id}</code> · {status.trust_circle.member_count} signed member(s) · CRL v{status.trust_circle.crl_version} ({status.trust_circle.revoked_count} revoked)
            {:else}
              Initializing Trust Circle root identity...
            {/if}
          </div>
        </div>
        <button class="btn-primary-sm" onclick={syncTrustCircle}>Sync Circle Now</button>
      </div>

      <div class="surface-card">
        <div class="card-top">
          <div>
            <h3 style="margin: 0 0 4px;">Ecosystem Doctor</h3>
            <div class="file-meta">
              {#if doctorReport}
                {doctorReport.healthy_count} / {doctorReport.total_count} system dependencies healthy
              {:else}
                Verify PipeWire, v4l2loopback, GStreamer, XDG Portal, Keyring, and KDE integration.
              {/if}
            </div>
          </div>
          <button class="btn-primary-sm" disabled={runningDoctor} onclick={runDoctor}>
            {runningDoctor ? 'Checking...' : doctorReport ? 'Re-run Doctor' : 'Run Health Check'}
          </button>
        </div>
        {#if doctorReport}
          <div class="files-list" style="margin-top: 12px;">
            {#each doctorReport.checks as chk}
              <div class="file-item">
                <div>
                  <strong>
                    {chk.status === 'ok' ? '✓' : chk.status === 'warn' ? '!' : '✕'} {chk.name}
                  </strong>
                  <div class="file-meta">{chk.detail}</div>
                  {#if chk.fix_command}
                    <div class="file-meta"><code>{chk.fix_command}</code></div>
                  {/if}
                </div>
                {#if chk.fix_command}
                  <button class="btn-soft" onclick={() => copyFixCommand(chk.fix_command!)}>
                    Copy Fix
                  </button>
                {:else}
                  <span class="device-badge badge-indigo">Ready</span>
                {/if}
              </div>
            {/each}
          </div>
        {/if}
      </div>

      <div class="hub-bottom">
        <div class="surface-card">
          <h3>Paired Devices ({status?.paired_peers.length ?? 0})</h3>
          {#if status && status.paired_peers.length > 0}
            <div class="files-list">
              {#each status.paired_peers as peer}
                <div class="peer-card">
                  <div>
                    <strong>{peer.device_name}</strong>
                    <div class="file-meta">
                      {peer.device_type}{peer.app_version ? ` · v${peer.app_version}` : ''} · SHA-256 {formatFp(peer.fingerprint)}
                    </div>
                  </div>
                  <div class="pill-row">
                    <button class="perm-pill" class:on={peer.permissions.input} onclick={() => togglePeerPerm(peer, 'input')}>Input</button>
                    <button class="perm-pill" class:on={peer.permissions.clipboard} onclick={() => togglePeerPerm(peer, 'clipboard')}>Clip</button>
                    <button class="perm-pill" class:on={peer.permissions.notifications ?? true} onclick={() => togglePeerPerm(peer, 'notifications')}>Notif</button>
                    <button class="perm-pill" class:on={effectiveFilesMode(peer) !== 'deny'} onclick={() => togglePeerPerm(peer, 'files')}>
                      Files: {effectiveFilesMode(peer)}
                    </button>
                    <button class="perm-pill" class:on={peer.permissions.screen ?? false} onclick={() => togglePeerPerm(peer, 'screen')}>Screen</button>
                    <button class="perm-pill" class:on={peer.permissions.camera ?? false} onclick={() => togglePeerPerm(peer, 'camera')}>Cam</button>
                    <button class="perm-pill" class:on={peer.permissions.mic ?? false} onclick={() => togglePeerPerm(peer, 'mic')}>Mic</button>
                    <button class="perm-pill" class:on={peer.permissions.audio ?? false} onclick={() => togglePeerPerm(peer, 'audio')}>Audio</button>
                    <button class="perm-pill" class:on={peer.permissions.storage ?? false} onclick={() => togglePeerPerm(peer, 'storage')}>Storage</button>
                    <button class="perm-pill" class:on={peer.permissions.quick_actions ?? false} onclick={() => togglePeerPerm(peer, 'quick_actions')}>Actions</button>
                    <button class="btn-revoke-pill" onclick={() => revokePeer(peer)}>Revoke</button>
                  </div>
                </div>
              {/each}
            </div>
          {:else}
            <p class="muted-copy">No paired devices yet. Open Pairing Mode to link your Phone or TV.</p>
          {/if}
        </div>

        <div class="surface-card">
          <div class="card-top">
            <h3>Phone Notifications</h3>
            {#if status && status.recent_notifications.length > 0}
              <button class="btn-soft" onclick={clearNotifications}>Clear</button>
            {/if}
          </div>
          {#if status && status.recent_notifications.length > 0}
            <div class="files-list">
              {#each status.recent_notifications as n}
                <div class="notif-card">
                  <div class="notif-head">
                    <strong>{n.app_name}</strong>
                    <div class="pill-row" style="align-items: center;">
                      <span>{new Date(n.timestamp).toLocaleTimeString()}</span>
                      <button class="btn-dismiss-xs" onclick={() => dismissNotif(n.notification_id)}>
                        Dismiss
                      </button>
                    </div>
                  </div>
                  <div class="notif-title">{n.title}</div>
                  {#if n.body}<div class="file-meta">{n.body}</div>{/if}
                  {#if n.can_reply}
                    <form
                      class="reply-row"
                      onsubmit={(e) => { e.preventDefault(); sendQuickReply(n.notification_id); }}
                    >
                      <input
                        type="text"
                        value={replyDrafts[n.notification_id] ?? ''}
                        oninput={(e) => {
                          replyDrafts = {
                            ...replyDrafts,
                            [n.notification_id]: (e.currentTarget as HTMLInputElement).value,
                          };
                        }}
                        placeholder={`${n.reply_label || 'Quick reply'}...`}
                      />
                      <button type="submit" class="btn-primary-sm">Reply</button>
                    </form>
                  {/if}
                </div>
              {/each}
            </div>
          {:else}
            <p class="muted-copy">Phone notifications mirror here over your encrypted channel.</p>
          {/if}
        </div>
      </div>
    {/if}
  </main>

  {#if dragHovering}
    <div class="drop-overlay">
      <div class="drop-box">
        <div class="eyebrow">AIRDROP QUICK DROP</div>
        <h2>Drop files anywhere to send over LAN</h2>
        <p class="muted-copy">Release to send to Phone, Android TV, or Cast directly to TV.</p>
      </div>
    </div>
  {/if}

  {#if droppedPaths.length > 0}
    <div class="drop-modal-backdrop">
      <div class="drop-modal">
        <div class="eyebrow">QUICK DROP · {droppedPaths.length} FILE{droppedPaths.length > 1 ? 'S' : ''}</div>
        <h3 style="margin: 6px 0 8px;">{droppedPaths[0].split(/[\\/]/).pop()}</h3>
        {#if droppedPaths.length > 1}
          <div class="file-meta">+ {droppedPaths.length - 1} more item(s)</div>
        {/if}
        <div class="pill-row" style="margin-top: 14px;">
          <button class="btn-primary-sm" onclick={() => sendDroppedFiles('phone')}>Send to Phone</button>
          <button class="btn-coral-sm" onclick={() => sendDroppedFiles('tv')}>Send to TV</button>
          <button class="btn-teal-sm" onclick={() => sendDroppedFiles('cast')}>Cast to TV</button>
          <button class="btn-soft" onclick={() => (droppedPaths = [])}>Cancel</button>
        </div>
      </div>
    </div>
  {/if}

  {#if toastMsg}
    <div class="snackbar">{toastMsg}</div>
  {/if}
</div>

<style>
  .shell {
    display: flex;
    min-height: 100vh;
    background: var(--m3-canvas);
    color: var(--m3-ink);
  }

  .rail {
    width: 96px;
    padding: 32px 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 22px;
    flex: none;
  }

  .rail-item {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
    border: 0;
    background: transparent;
    color: var(--m3-ink);
    font-size: 12px;
    font-weight: 600;
    cursor: pointer;
    padding: 0;
  }

  .rail-item.active {
    font-weight: 800;
  }

  .rail-pill {
    position: relative;
    width: 64px;
    height: 40px;
    border-radius: 20px;
    display: grid;
    place-items: center;
    color: var(--m3-ink-muted);
    transition: background-color 200ms var(--m3-ease), color 200ms var(--m3-ease), transform 220ms var(--m3-spring);
  }

  .rail-badge {
    position: absolute;
    top: -4px;
    right: 6px;
    min-width: 18px;
    height: 18px;
    padding: 0 5px;
    border-radius: 9px;
    background: var(--m3-coral);
    color: #fff;
    font-size: 11px;
    font-weight: 800;
    display: grid;
    place-items: center;
  }

  .rail-item:hover .rail-pill {
    background: rgba(63, 67, 176, 0.12);
  }

  .rail-item.active .rail-pill {
    background: var(--m3-primary);
    color: #fff;
  }

  .workspace {
    flex: 1;
    padding: 32px 36px 32px 8px;
    display: flex;
    flex-direction: column;
    gap: 22px;
    min-width: 0;
  }

  .hero {
    display: flex;
    justify-content: space-between;
    align-items: flex-end;
    gap: 20px;
    flex-wrap: wrap;
  }

  .eyebrow {
    font-size: 13px;
    font-weight: 800;
    letter-spacing: 0.1em;
    color: var(--m3-primary);
  }

  h1 {
    margin: 6px 0 0;
    font-size: 56px;
    line-height: 1;
    font-weight: 900;
    letter-spacing: -0.03em;
  }

  h2 {
    margin: 0 0 8px;
    font-size: 24px;
    font-weight: 900;
    letter-spacing: -0.02em;
  }

  h3 {
    margin: 0 0 10px;
    font-size: 19px;
    font-weight: 800;
  }

  .hero-actions {
    display: flex;
    gap: 12px;
  }

  .btn-primary-xl {
    height: 56px;
    padding: 0 30px;
    border: 0;
    border-radius: 28px;
    background: var(--m3-primary);
    color: #fff;
    font-size: 16px;
    font-weight: 800;
    cursor: pointer;
  }

  .btn-secondary-xl {
    height: 56px;
    padding: 0 26px;
    border: 0;
    border-radius: 28px;
    background: var(--m3-primary-container);
    color: var(--m3-on-primary-container);
    font-size: 16px;
    font-weight: 800;
    cursor: pointer;
  }

  .device-grid {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 20px;
  }

  .device-card {
    border: 0;
    text-align: left;
    border-radius: 44px;
    padding: 26px 28px;
    display: flex;
    flex-direction: column;
    gap: 12px;
    cursor: pointer;
    position: relative;
  }

  .device-card:hover {
    transform: translateY(-2px);
  }

  .device-card.selected-card {
    box-shadow: 0 0 0 4px rgba(63, 67, 176, 0.35);
  }

  .card-indigo {
    background: var(--m3-primary);
    color: #fff;
    cursor: default;
  }

  .card-coral {
    background: var(--m3-coral-container);
    color: var(--m3-on-coral-container);
  }

  .card-teal {
    background: var(--m3-teal-container);
    color: var(--m3-on-teal-container);
  }

  .blob {
    width: 72px;
    height: 72px;
    display: grid;
    place-items: center;
  }

  .blob-pc {
    border-radius: 62% 38% 55% 45% / 50% 60% 40% 50%;
    background: var(--m3-primary-soft);
  }

  .blob-phone {
    border-radius: 40% 60% 45% 55% / 60% 40% 60% 40%;
    background: var(--m3-coral);
  }

  .blob-tv {
    border-radius: 50% 50% 38% 62% / 45% 55% 45% 55%;
    background: var(--m3-teal);
  }

  .device-title {
    font-size: 28px;
    font-weight: 900;
    letter-spacing: -0.02em;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .device-sub {
    font-size: 14px;
    font-weight: 600;
    color: var(--m3-primary-soft);
  }

  .coral-muted { color: var(--m3-coral-muted); }
  .teal-muted { color: var(--m3-teal-muted); }

  .device-badge {
    align-self: flex-start;
    padding: 8px 14px;
    border-radius: 14px;
    font-size: 13px;
    font-weight: 800;
  }

  .badge-indigo { background: var(--m3-primary-soft); color: var(--m3-on-primary-container); }
  .badge-white-coral { background: #fff; color: var(--m3-on-coral-container); }
  .badge-white-teal { background: #fff; color: var(--m3-on-teal-container); }

  .hub-bottom {
    display: grid;
    grid-template-columns: 1.1fr 1fr;
    gap: 20px;
    flex: 1;
  }

  .surface-card {
    background: var(--m3-surface);
    border-radius: 40px;
    padding: 26px 30px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .perm-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    height: 60px;
    font-size: 17px;
    font-weight: 600;
  }

  .perm-row.dim {
    opacity: 0.45;
  }

  .m3-switch {
    width: 60px;
    height: 34px;
    border: 2px solid var(--m3-outline);
    border-radius: 17px;
    background: #fff;
    padding: 0;
    position: relative;
    cursor: pointer;
    flex: none;
  }

  .m3-switch.on {
    border-color: var(--m3-primary);
    background: var(--m3-primary);
  }

  .m3-thumb {
    position: absolute;
    top: 7px;
    left: 6px;
    width: 16px;
    height: 16px;
    border-radius: 12px;
    background: var(--m3-outline);
    transition: all 220ms var(--m3-spring);
  }

  .m3-switch.on .m3-thumb {
    top: 3px;
    left: 30px;
    width: 24px;
    height: 24px;
    background: #fff;
  }

  .coral-panel {
    background: var(--m3-coral-container);
    color: var(--m3-on-coral-container);
    border-radius: 40px;
    padding: 26px 30px;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .coral-eyebrow {
    font-size: 13px;
    font-weight: 800;
    letter-spacing: 0.08em;
    color: var(--m3-coral-muted);
  }

  .coral-heading {
    margin: 0;
    font-size: 26px;
    font-weight: 900;
    line-height: 1.15;
  }

  .coral-body {
    margin: 0;
    font-size: 15px;
    font-weight: 600;
    color: var(--m3-coral-muted);
    line-height: 1.45;
  }

  .code-giant {
    font-size: 42px;
    font-weight: 900;
    letter-spacing: 0.06em;
    color: var(--m3-coral);
    font-variant-numeric: tabular-nums;
  }

  .coral-meta {
    font-size: 13px;
    font-weight: 700;
    color: var(--m3-coral-muted);
  }

  .pair-open-grid {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 14px;
  }

  .qr-pill {
    background: #fff;
    padding: 10px;
    border-radius: 24px;
    flex: none;
  }

  .coral-actions {
    display: flex;
    gap: 12px;
    margin-top: auto;
  }

  .btn-coral-solid {
    flex: 1;
    height: 54px;
    border: 0;
    border-radius: 27px;
    background: var(--m3-coral);
    color: #fff;
    font-size: 16px;
    font-weight: 800;
    cursor: pointer;
  }

  .btn-coral-white {
    flex: 1;
    height: 54px;
    border: 0;
    border-radius: 27px;
    background: #fff;
    color: var(--m3-on-coral-container);
    font-size: 16px;
    font-weight: 800;
    cursor: pointer;
  }

  /* Secondary tabs */
  .sub-header {
    display: flex;
    justify-content: space-between;
    align-items: flex-end;
    gap: 16px;
  }

  .sub-header h2 {
    font-size: 38px;
    margin: 4px 0 0;
  }

  .connected-seg {
    display: flex;
    gap: 4px;
  }

  .seg-left,
  .seg-right {
    height: 48px;
    padding: 0 24px;
    border: 0;
    background: #fff;
    color: var(--m3-ink);
    font-size: 15px;
    font-weight: 800;
    cursor: pointer;
  }

  .seg-left { border-radius: 24px 10px 10px 24px; }
  .seg-right { border-radius: 10px 24px 24px 10px; }

  .seg-active {
    background: var(--m3-primary);
    color: #fff;
  }

  .control-layout {
    display: grid;
    grid-template-columns: 1.05fr 1fr;
    gap: 20px;
  }

  .right-col {
    display: flex;
    flex-direction: column;
    gap: 20px;
  }

  .card-top {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
  }

  .dpad-cluster {
    display: grid;
    grid-template-columns: repeat(3, 62px);
    gap: 8px;
    justify-content: center;
    margin: 8px 0 12px;
  }

  .key-circle {
    height: 58px;
    border: 0;
    border-radius: 22px;
    background: var(--m3-surface-soft);
    color: var(--m3-ink);
    font-size: 18px;
    font-weight: 800;
    cursor: pointer;
  }

  .key-ok {
    height: 58px;
    border: 0;
    border-radius: 29px;
    background: var(--m3-primary);
    color: #fff;
    font-size: 16px;
    font-weight: 900;
    cursor: pointer;
  }

  .pill-row {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .btn-soft {
    height: 40px;
    padding: 0 16px;
    border: 0;
    border-radius: 20px;
    background: var(--m3-surface-soft);
    color: var(--m3-ink);
    font-size: 14px;
    font-weight: 700;
    cursor: pointer;
  }

  .btn-primary-sm {
    height: 42px;
    padding: 0 18px;
    border: 0;
    border-radius: 21px;
    background: var(--m3-primary);
    color: #fff;
    font-size: 14px;
    font-weight: 800;
    cursor: pointer;
  }

  .btn-coral-sm {
    height: 42px;
    padding: 0 18px;
    border: 0;
    border-radius: 21px;
    background: var(--m3-coral);
    color: #fff;
    font-size: 14px;
    font-weight: 800;
    cursor: pointer;
  }

  .btn-teal-sm {
    height: 42px;
    padding: 0 18px;
    border: 0;
    border-radius: 21px;
    background: var(--m3-teal);
    color: #fff;
    font-size: 14px;
    font-weight: 800;
    cursor: pointer;
  }

  .numpad-grid {
    display: grid;
    grid-template-columns: repeat(5, 1fr);
    gap: 8px;
    margin-top: 8px;
  }

  .text-send-row,
  .file-drop-row {
    display: flex;
    gap: 8px;
    margin-top: 10px;
  }

  input[type='text'],
  .media-select {
    flex: 1;
    height: 44px;
    padding: 0 16px;
    border: 0;
    border-radius: 22px;
    background: var(--m3-surface-soft);
    color: var(--m3-ink);
    font-size: 14px;
    font-weight: 600;
  }

  .media-select {
    flex: 0 0 110px;
  }

  .apps-wrap {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .app-chip {
    height: 40px;
    padding: 0 16px;
    border: 0;
    border-radius: 20px;
    font-size: 14px;
    font-weight: 800;
    cursor: pointer;
  }

  .preview-img {
    width: 100%;
    max-height: 260px;
    object-fit: contain;
    border-radius: 24px;
    background: #1b1b24;
    cursor: crosshair;
  }

  .files-list {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .file-item,
  .peer-card,
  .notif-card {
    background: var(--m3-surface-soft);
    border-radius: 24px;
    padding: 14px 18px;
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
    flex-wrap: wrap;
  }

  .notif-card {
    display: block;
  }

  .notif-head {
    display: flex;
    justify-content: space-between;
    font-size: 13px;
    color: var(--m3-primary);
    margin-bottom: 4px;
  }

  .notif-title {
    font-weight: 800;
    font-size: 15px;
  }

  .file-meta,
  .muted-copy {
    font-size: 14px;
    font-weight: 600;
    color: var(--m3-ink-muted);
    margin: 4px 0 0;
  }

  .perm-pill {
    height: 34px;
    padding: 0 14px;
    border: 2px solid var(--m3-outline);
    border-radius: 17px;
    background: #fff;
    color: var(--m3-ink-muted);
    font-size: 13px;
    font-weight: 800;
    cursor: pointer;
  }

  .perm-pill.on {
    border-color: var(--m3-primary);
    background: var(--m3-primary);
    color: #fff;
  }

  .btn-revoke-pill {
    height: 34px;
    padding: 0 14px;
    border: 0;
    border-radius: 17px;
    background: var(--m3-coral-container);
    color: var(--m3-on-coral-container);
    font-size: 13px;
    font-weight: 800;
    cursor: pointer;
  }

  .mode-seg {
    display: inline-flex;
    gap: 3px;
    background: var(--m3-surface-soft);
    padding: 4px;
    border-radius: 18px;
  }

  .mode-btn {
    height: 30px;
    padding: 0 12px;
    border: 0;
    border-radius: 14px;
    background: transparent;
    color: var(--m3-ink-muted);
    font-size: 13px;
    font-weight: 800;
    cursor: pointer;
  }

  .mode-btn.active {
    background: var(--m3-primary);
    color: #fff;
  }

  .transfer-prompt-panel {
    gap: 14px;
  }

  .prompt-row {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
    flex-wrap: wrap;
    background: rgba(255, 255, 255, 0.72);
    border-radius: 22px;
    padding: 14px 18px;
  }

  .transfer-item {
    background: var(--m3-surface-soft);
    border-radius: 24px;
    padding: 14px 18px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .transfer-head {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
    flex-wrap: wrap;
  }

  .progress-track {
    width: 100%;
    height: 8px;
    border-radius: 4px;
    background: rgba(63, 67, 176, 0.14);
    overflow: hidden;
  }

  .progress-fill {
    height: 100%;
    border-radius: 4px;
    background: var(--m3-primary);
    transition: width 180ms ease-out;
  }

  .progress-fill.done {
    background: var(--m3-teal);
  }

  .continuity-strip {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(300px, 1fr));
    gap: 16px;
  }

  .continuity-card {
    padding: 18px 24px;
    border-radius: 32px;
  }

  .media-title {
    display: block;
    font-size: 16px;
    font-weight: 800;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .reply-row {
    display: flex;
    gap: 8px;
    margin-top: 10px;
  }

  .btn-dismiss-xs {
    height: 26px;
    padding: 0 10px;
    border: 0;
    border-radius: 13px;
    background: rgba(63, 67, 176, 0.12);
    color: var(--m3-primary);
    font-size: 12px;
    font-weight: 800;
    cursor: pointer;
  }

  .uc-pad {
    position: relative;
    overflow: hidden;
    margin-top: 10px;
    min-height: 190px;
    border-radius: 26px;
    border: 2px dashed var(--m3-outline);
    background: var(--m3-surface-soft);
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 4px;
    text-align: center;
    padding: 16px;
    cursor: crosshair;
    user-select: none;
    color: var(--m3-ink);
  }

  .uc-dot {
    position: absolute;
    width: 18px;
    height: 18px;
    margin-left: -9px;
    margin-top: -9px;
    border-radius: 999px;
    background: #a63b1f;
    border: 3px solid #fff;
    box-shadow: 0 2px 10px rgba(0, 0, 0, 0.32);
    pointer-events: none;
  }

  .uc-pad.locked {
    border-style: solid;
    border-color: var(--m3-primary);
    background: var(--m3-primary-container);
    color: var(--m3-on-primary-container);
  }

  .uc-pad span {
    font-size: 13px;
    font-weight: 600;
    color: var(--m3-ink-muted);
  }

  .telemetry-line {
    font-size: 12px;
    font-weight: 700;
    opacity: 0.85;
  }

  .card-badge-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
  }

  .ring-pill {
    border: 0;
    border-radius: 999px;
    padding: 6px 12px;
    font-size: 12px;
    font-weight: 800;
    background: rgba(255, 255, 255, 0.85);
    color: var(--m3-ink);
    cursor: pointer;
  }

  .quick-actions-row {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-top: 2px;
  }

  .qa-chip {
    border: 0;
    border-radius: 999px;
    padding: 4px 10px;
    font-size: 11px;
    font-weight: 800;
    background: rgba(255, 255, 255, 0.58);
    color: #3a0b00;
    cursor: pointer;
  }

  .qa-chip:hover {
    background: rgba(255, 255, 255, 0.9);
  }

  .drop-overlay,
  .drop-modal-backdrop {
    position: fixed;
    inset: 0;
    background: rgba(27, 27, 36, 0.48);
    backdrop-filter: blur(8px);
    display: grid;
    place-items: center;
    z-index: 80;
  }

  .drop-box,
  .drop-modal {
    background: #fff;
    border-radius: 36px;
    padding: 32px 36px;
    max-width: 520px;
    width: calc(100% - 48px);
    box-shadow: 0 24px 64px rgba(0, 0, 0, 0.25);
    border: 3px dashed var(--m3-primary);
  }

  .drop-modal {
    border-style: solid;
  }

  .snackbar {
    position: fixed;
    bottom: 24px;
    left: 50%;
    transform: translateX(-50%);
    background: var(--m3-ink);
    color: #fff;
    padding: 12px 24px;
    border-radius: 28px;
    font-weight: 800;
    font-size: 14px;
    box-shadow: 0 12px 32px rgba(27, 27, 36, 0.28);
    z-index: 50;
  }
</style>
