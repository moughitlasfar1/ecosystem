<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { getCurrentWebview } from '@tauri-apps/api/webview';
  import QRCode from 'qrcode';
  import { isRtl, t as tr, type I18nKey, type Locale } from './lib/i18n';
  import {
    applyThemeToDocument,
    findPresetById,
    findPresetBySeed,
    loadSavedTheme,
    saveTheme,
    subscribeSystemColorScheme,
    THEME_PRESETS,
    type ThemeConfig,
    type ThemeMode,
    type ThemePreset,
  } from './lib/theme';
  import type {
    AdbDeviceInfo,
    ClipboardHistorySummary,
    DeviceTelemetryInfo,
    DoctorReport,
    FileConsentMode,
    HubStatus,
    PairedPeer,
    PendingPairInfo,
    PendingTransferPrompt,
    SharedFileEntry,
    TransferSummary,
    TrustCircleBackupResult,
    UpdateCheckResult,
  } from './lib/types';

  type TabId = 'hub' | 'control' | 'studio' | 'files' | 'security';
  type UiMode = 'simple' | 'advanced';
  type PresetId = 'remote' | 'everyday' | 'everything';

  interface PaletteCommand {
    id: string;
    title: string;
    subtitle: string;
    keywords: string;
    badge?: string;
    run: () => void | Promise<void>;
  }

  let activeTab = $state<TabId>('hub');
  let uiMode = $state<UiMode>(
    typeof localStorage !== 'undefined' && localStorage.getItem('ecosystem_ui_mode') === 'advanced'
      ? 'advanced'
      : 'simple'
  );
  let status: HubStatus | null = $state(null);
  let adbTargets: AdbDeviceInfo[] = $state([]);
  let receivedFiles: SharedFileEntry[] = $state([]);
  let activeTarget = $state<'tv' | 'phone'>('tv');
  let selectedPeerType = $state<'phone' | 'tv'>('phone');
  let selectedStudioPeerId = $state<string>('');

  let remoteText = $state('');
  let tvVoiceManualQuery = $state('');
  let showNumpad = $state(false);
  let tvVolDraft = $state<number | null>(null);
  let toastMsg = $state('');
  let toastTimer: ReturnType<typeof setTimeout> | null = null;

  let screenSnap = $state('');
  let loadingSnap = $state(false);
  let dragStart: { x: number; y: number } | null = null;

  let selectedFilePath = $state('');
  let castMediaType = $state<'video' | 'audio' | 'image'>('video');
  let sendingFile = $state(false);
  let browsingFile = $state(false);
  let handoffUrlInput = $state('');
  let replyDrafts = $state<Record<string, string>>({});
  let audioTarget = $state<'phone' | 'tv'>('phone');
  let cameraPreview = $state('');
  let ucTarget = $state<'phone' | 'tv'>('phone');
  let ucEdge = $state<'right' | 'left'>('right');
  let ucPointerLocked = $state(false);
  let ucOsPointerLocked = $state(false);
  let ucCursorX = $state(0.5);
  let ucCursorY = $state(0.5);
  let ucDragStart: { x: number; y: number; clientX: number; clientY: number } | null = null;
  let ucLastMoveMs = 0;

  let tvMouseActive = $state(false);
  let tvMousePointerLocked = $state(false);
  let tvMouseSensitivity = $state(1.5);
  let tvMousePadEl: HTMLElement | null = $state(null);
  let tvMouseLastX: number | null = null;
  let tvMouseLastY: number | null = null;
  let tvMousePendingDx = 0;
  let tvMousePendingDy = 0;
  let tvMouseFlushTimer: ReturnType<typeof setTimeout> | null = null;
  const tvMouseHeldButtons = new Set<'left' | 'right' | 'middle'>();
  let ucLastClientX: number | null = null;
  let ucLastClientY: number | null = null;
  let dragHovering = $state(false);
  let droppedPaths = $state<string[]>([]);
  let ringingTarget = $state<'phone' | 'tv' | null>(null);
  let storageFolder = $state<'camera' | 'screenshots' | 'downloads' | 'documents'>('camera');
  let loadingStorage = $state(false);
  let updateInfo = $state<UpdateCheckResult | null>(null);
  let checkingUpdates = $state(false);
  let doctorReport = $state<DoctorReport | null>(null);
  let runningDoctor = $state(false);
  let circlePanelMode = $state<'none' | 'backup' | 'restore'>('none');
  let circleBackupPassphrase = $state('');
  let circleBackupResult = $state<TrustCircleBackupResult | null>(null);
  let circleRestoreJson = $state('');
  let circleRestorePassphrase = $state('');

  let qrDataUrl = $state('');
  let lastQrUri = '';
  let copiedUri = $state(false);
  let guestQrDataUrl = $state('');
  let lastGuestUrl = '';

  let locale = $state<Locale>(
    typeof localStorage !== 'undefined' &&
      (localStorage.getItem('ecosystem_locale') === 'fr' ||
        localStorage.getItem('ecosystem_locale') === 'ar')
      ? (localStorage.getItem('ecosystem_locale') as Locale)
      : 'en'
  );
  let themeConfig = $state<ThemeConfig>(loadSavedTheme());
  let lastAppliedRemoteThemeTs = 0;

  function setLocale(next: Locale) {
    locale = next;
    if (typeof localStorage !== 'undefined') {
      localStorage.setItem('ecosystem_locale', next);
    }
  }

  function msg(key: I18nKey): string {
    return tr(locale, key);
  }

  async function applyAndSyncTheme(next: ThemeConfig) {
    themeConfig = next;
    saveTheme(next);
    applyThemeToDocument(next);
    try {
      await invoke('sync_theme', {
        seed: next.seed,
        mode: next.mode,
        useDynamicColor: false,
        presetId: next.presetId,
      });
    } catch {
      // Ignore if invoked outside Tauri webview
    }
  }

  function setThemeMode(mode: ThemeMode) {
    applyAndSyncTheme({ ...themeConfig, mode });
  }

  function selectThemePreset(preset: ThemePreset) {
    applyAndSyncTheme({
      ...themeConfig,
      presetId: preset.id,
      seed: preset.seed,
    });
  }

  $effect(() => {
    applyThemeToDocument(themeConfig);
  });

  $effect(() => {
    if (typeof document !== 'undefined') {
      document.documentElement.lang = locale;
      document.documentElement.dir = isRtl(locale) ? 'rtl' : 'ltr';
    }
  });

  // First-Run 60s Wizard state
  let showWizard = $state(false);
  let wizardStep = $state<1 | 2 | 3>(1);
  let wizardPeerId = $state<string | null>(null);
  let wizardBaselineIds = new Set<string>();
  let wizardAutoChecked = false;

  // Slideable Now Playing layout in Hub view
  let hubNpAtBottom = $state(localStorage.getItem('ecosystem_hub_np_bottom') === 'true');
  let hubNpCollapsed = $state(localStorage.getItem('ecosystem_hub_np_collapsed') === 'true');
  let hubNpDragOffset = $state(0);
  let hubNpDragging = false;
  let hubNpStartY = 0;

  function toggleHubNpPosition() {
    hubNpAtBottom = !hubNpAtBottom;
    hubNpCollapsed = false;
    try {
      localStorage.setItem('ecosystem_hub_np_bottom', String(hubNpAtBottom));
      localStorage.setItem('ecosystem_hub_np_collapsed', 'false');
    } catch {}
  }

  function toggleHubNpCollapsed() {
    hubNpCollapsed = !hubNpCollapsed;
    try {
      localStorage.setItem('ecosystem_hub_np_collapsed', String(hubNpCollapsed));
    } catch {}
  }

  function onHubNpPointerDown(e: PointerEvent) {
    if ((e.target as HTMLElement | null)?.closest('button, input')) return;
    hubNpDragging = true;
    hubNpStartY = e.clientY;
    hubNpDragOffset = 0;
  }

  function onHubNpPointerMove(e: PointerEvent) {
    if (!hubNpDragging) return;
    hubNpDragOffset = Math.max(-36, Math.min(36, e.clientY - hubNpStartY));
  }

  function onHubNpPointerUp(e: PointerEvent) {
    if (!hubNpDragging) return;
    hubNpDragging = false;
    const dy = e.clientY - hubNpStartY;
    hubNpDragOffset = 0;
    if (Math.abs(dy) < 28) return;
    if (dy < 0) {
      if (hubNpAtBottom && hubNpCollapsed) hubNpCollapsed = false;
      else if (hubNpAtBottom) hubNpAtBottom = false;
      else if (!hubNpCollapsed) hubNpCollapsed = true;
    } else {
      if (!hubNpAtBottom && hubNpCollapsed) hubNpCollapsed = false;
      else if (!hubNpAtBottom) hubNpAtBottom = true;
      else if (!hubNpCollapsed) hubNpCollapsed = true;
    }
    try {
      localStorage.setItem('ecosystem_hub_np_bottom', String(hubNpAtBottom));
      localStorage.setItem('ecosystem_hub_np_collapsed', String(hubNpCollapsed));
    } catch {}
  }

  // Ctrl+K Command Palette state
  let showPalette = $state(false);
  let paletteQuery = $state('');
  let paletteIdx = $state(0);
  let paletteInputEl: HTMLInputElement | null = $state(null);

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

  function peerLabel(deviceId?: string | null): string {
    if (!deviceId) return '';
    const found = status?.paired_peers.find((p) => p.device_id === deviceId);
    return found ? found.device_name : deviceId.slice(0, 12);
  }

  function isPeerConnected(deviceId: string): boolean {
    return status?.connected_peer_ids?.includes(deviceId) ?? false;
  }

  function resolveTargetPeerId(preferredType?: 'phone' | 'tv'): string | null {
    const peers = status?.paired_peers ?? [];
    if (selectedStudioPeerId) {
      const explicit = peers.find((p) => p.device_id === selectedStudioPeerId);
      if (explicit && (!preferredType || explicit.device_type === preferredType)) {
        return explicit.device_id;
      }
    }
    const candidates = preferredType
      ? peers.filter((p) => p.device_type === preferredType)
      : peers;
    const connected = candidates.filter((p) => isPeerConnected(p.device_id));
    if (connected.length === 1) return connected[0].device_id;
    if (connected.length > 1) return null;
    return candidates.length === 1 ? candidates[0].device_id : null;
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

  async function updateGuestQr(url?: string) {
    if (!url) {
      guestQrDataUrl = '';
      lastGuestUrl = '';
      return;
    }
    if (url === lastGuestUrl) return;
    lastGuestUrl = url;
    try {
      guestQrDataUrl = await QRCode.toDataURL(url, {
        width: 140,
        margin: 1,
        color: { dark: '#002021', light: '#FFFFFF' },
      });
    } catch {
      guestQrDataUrl = '';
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
      await Promise.all([updateQr(next.pairing_uri), updateGuestQr(next.guest_remote?.url)]);

      const remoteTheme = next.theme_state;
      if (
        remoteTheme &&
        remoteTheme.updated_at > lastAppliedRemoteThemeTs &&
        remoteTheme.source_device_id !== next.device_id
      ) {
        lastAppliedRemoteThemeTs = remoteTheme.updated_at;
        const matched =
          findPresetById(remoteTheme.preset_id) ?? findPresetBySeed(remoteTheme.seed);
        const mode: ThemeMode =
          remoteTheme.mode === 'light' ||
          remoteTheme.mode === 'dark' ||
          remoteTheme.mode === 'system'
            ? remoteTheme.mode
            : 'system';
        const nextCfg: ThemeConfig = {
          mode,
          seed: (remoteTheme.seed | 0xff000000) >>> 0,
          presetId: matched?.id ?? remoteTheme.preset_id ?? 'custom',
        };
        themeConfig = nextCfg;
        saveTheme(nextCfg);
        applyThemeToDocument(nextCfg);
      }

      if (!wizardAutoChecked) {
        wizardAutoChecked = true;
        const done = typeof localStorage !== 'undefined' && localStorage.getItem('ecosystem_wizard_done') === '1';
        if (!done && next.paired_peers.length === 0) {
          await openWizard();
        }
      }

      if (showWizard) {
        if (wizardStep === 1 && next.pending_pairs.length > 0) {
          wizardStep = 2;
        } else if ((wizardStep === 1 || wizardStep === 2) && next.pending_pairs.length === 0) {
          const newlyAdded = next.paired_peers.find((p) => !wizardBaselineIds.has(p.device_id));
          if (newlyAdded) {
            wizardPeerId = newlyAdded.device_id;
            wizardStep = 3;
          }
        }
      }

      if (next.camera?.active && activeTab === 'studio') {
        const snap = await invoke<string | null>('get_camera_preview');
        if (snap) cameraPreview = snap;
      }
    } catch {
      // Ignore transient errors
    }
  }

  function setUiMode(mode: UiMode) {
    uiMode = mode;
    if (typeof localStorage !== 'undefined') {
      localStorage.setItem('ecosystem_ui_mode', mode);
    }
    if (mode === 'simple' && (activeTab === 'studio' || activeTab === 'security')) {
      activeTab = 'hub';
    }
  }

  function toggleUiMode() {
    setUiMode(uiMode === 'simple' ? 'advanced' : 'simple');
    showToast(uiMode === 'simple' ? 'Switched to Simple Mode' : 'Switched to Advanced Mode');
  }

  async function openWizard() {
    wizardBaselineIds = new Set((status?.paired_peers ?? []).map((p) => p.device_id));
    wizardPeerId = null;
    wizardStep = (status?.pending_pairs?.length ?? 0) > 0 ? 2 : 1;
    showWizard = true;
    await invoke<string>('enable_pairing_mode');
    await refreshStatus();
  }

  async function closeWizard(markDone: boolean) {
    showWizard = false;
    if (markDone && typeof localStorage !== 'undefined') {
      localStorage.setItem('ecosystem_wizard_done', '1');
    }
  }

  async function applyPreset(deviceId: string, preset: PresetId) {
    try {
      await invoke<PairedPeer>('apply_permission_preset', { deviceId, preset });
      await refreshStatus();
      const label =
        preset === 'remote' ? 'Remote only' : preset === 'everyday' ? 'Everyday' : 'Everything';
      showToast(`Applied "${label}" preset ✓`);
    } catch (err) {
      showToast(String(err));
    }
  }

  async function wizardSelectPreset(preset: PresetId) {
    const targetId = wizardPeerId ?? selectedPeer()?.device_id ?? status?.paired_peers?.[0]?.device_id;
    if (targetId) {
      await applyPreset(targetId, preset);
    }
    await closeWizard(true);
  }

  async function pickAndDrop() {
    if (browsingFile) return;
    browsingFile = true;
    try {
      const picked = await invoke<string | null>('pick_local_file');
      if (picked) {
        selectedFilePath = picked;
        droppedPaths = [picked];
      }
    } catch (err) {
      console.error('[Ecosystem] pick_local_file failed:', err);
      showToast(String(err));
    } finally {
      browsingFile = false;
    }
  }

  async function pickAndSendFile(target: 'phone' | 'tv') {
    await browseFile();
    if (selectedFilePath.trim()) {
      await sendFileTo(target);
    }
  }

  async function castClipboardLink() {
    try {
      const url = await invoke<string>('cast_clipboard_url');
      showToast(`Casting clipboard link: ${url}`);
    } catch (err) {
      showToast(String(err));
    }
  }

  async function castSmart() {
    try {
      const url = await invoke<string>('cast_clipboard_url');
      showToast(`Casting clipboard link: ${url}`);
    } catch {
      await browseFile();
      if (selectedFilePath.trim()) {
        await castFile(selectedFilePath);
      }
    }
  }

  async function togglePinClipboard(id: string) {
    try {
      const pinned = await invoke<boolean>('toggle_pin_clipboard_item', { id });
      await refreshStatus();
      showToast(pinned ? 'Pinned to clipboard history' : 'Unpinned clipboard item');
    } catch (err) {
      showToast(String(err));
    }
  }

  async function applyClipboardItem(item: ClipboardHistorySummary, resend: boolean) {
    try {
      await invoke('apply_clipboard_history_item', { id: item.id, resend });
      showToast(resend ? 'Copied & synced to devices ✓' : 'Copied to PC clipboard ✓');
    } catch (err) {
      showToast(String(err));
    }
  }

  async function clearUnpinnedClipboard() {
    try {
      await invoke('clear_unpinned_clipboard_history');
      await refreshStatus();
      showToast('Cleared unpinned clipboard items');
    } catch (err) {
      showToast(String(err));
    }
  }

  async function openDownloadedPath(path: string) {
    try {
      await invoke('open_local_path', { path });
    } catch (err) {
      await openFolder();
      if (err) {
        // Fallback opens downloads folder cleanly
      }
    }
  }

  async function startGuestRemote() {
    try {
      await invoke('start_guest_remote', { ttlMins: 15 });
      await refreshStatus();
      setUiMode('advanced');
      activeTab = 'security';
      showToast('15-min Guest Web Remote QR created — approval required on join');
    } catch (err) {
      showToast(String(err));
    }
  }

  async function approveGuestRemote(approved: boolean) {
    try {
      await invoke('approve_guest_remote', { approved });
      await refreshStatus();
      showToast(approved ? 'Guest browser touchpad approved ✓' : 'Guest request denied');
    } catch (err) {
      showToast(String(err));
    }
  }

  async function revokeGuestRemote() {
    try {
      await invoke('revoke_guest_remote');
      await refreshStatus();
      showToast('Guest browser remote revoked immediately');
    } catch (err) {
      showToast(String(err));
    }
  }

  async function activateScene(scene: 'home' | 'movie') {
    if (scene === 'home') {
      activeTab = 'hub';
      if (status?.audio_sink?.active && status?.audio_sink?.target === 'tv') {
        await invoke('stop_audio_sink').catch(() => {});
      }
      const phone = pairedPhone();
      if (phone && !phone.permissions.clipboard) {
        await togglePeerPerm(phone, 'clipboard');
      }
      await refreshStatus();
      showToast(`${msg('scene.home')} ✓ ${msg('scene.home.tip')}`);
    } else {
      activeTarget = 'tv';
      audioTarget = 'tv';
      activeTab = 'control';
      showToast(`${msg('scene.movie')} ✓ ${msg('scene.movie.tip')}`);
    }
  }

  const paletteCommands = $derived<PaletteCommand[]>([
    {
      id: 'ring_phone',
      title: ringingTarget === 'phone' ? 'Stop Ringing Phone' : 'Ring Phone (Find My Device)',
      subtitle: 'Play loud alarm on Phone even in Silent / DND mode',
      keywords: 'find ring phone alarm locate',
      badge: 'Find',
      run: () => toggleRingDevice('phone'),
    },
    {
      id: 'ping_tv',
      title: ringingTarget === 'tv' ? 'Stop Pinging TV' : 'Ping Android TV',
      subtitle: 'Show full-screen alarm & chime on Android TV',
      keywords: 'find ping tv locate',
      badge: 'Find',
      run: () => toggleRingDevice('tv'),
    },
    {
      id: 'send_phone',
      title: 'Send File to Phone',
      subtitle: 'Pick a local file and send to Phone',
      keywords: 'send file drop share phone',
      badge: 'Send',
      run: () => pickAndSendFile('phone'),
    },
    {
      id: 'send_tv',
      title: 'Send File to Android TV',
      subtitle: 'Pick a local file and send to Android TV',
      keywords: 'send file drop share tv',
      badge: 'Send',
      run: () => pickAndSendFile('tv'),
    },
    {
      id: 'cast_clipboard',
      title: 'Cast Clipboard Link to TV / Phone',
      subtitle: 'Validate and cast the http(s):// link currently on your clipboard',
      keywords: 'cast url link clipboard youtube handoff',
      badge: 'Cast',
      run: () => castClipboardLink(),
    },
    {
      id: 'cast_file',
      title: 'Cast Local Video / Audio / Photo',
      subtitle: 'Choose a local media file to cast over encrypted stream',
      keywords: 'cast video media movie photo tv',
      badge: 'Cast',
      run: async () => {
        await browseFile();
        if (selectedFilePath.trim()) await castFile(selectedFilePath);
      },
    },
    {
      id: 'control_tv',
      title: 'Open TV Remote Control',
      subtitle: 'D-Pad, media buttons, and quick TV apps',
      keywords: 'remote control tv dpad apps',
      badge: 'Control',
      run: () => {
        activeTarget = 'tv';
        activeTab = 'control';
      },
    },
    {
      id: 'tv_mouse',
      title: tvMouseActive ? 'Stop TV Mouse (PC Mouse)' : 'Control TV Cursor with PC Mouse',
      subtitle: 'Capture your PC mouse & wheel to drive a real mouse cursor on Android TV (Ctrl+Shift+M)',
      keywords: 'tv mouse pc cursor pointer wheel click uhid android tv',
      badge: 'Control',
      run: () => {
        if (tvMouseActive) {
          return releaseTvMouse();
        }
        activeTarget = 'tv';
        activeTab = 'control';
        setTimeout(() => {
          const pad = (tvMousePadEl ?? document.querySelector('.tv-mouse-pad')) as HTMLElement | null;
          engageTvMouse(pad ?? undefined);
        }, 40);
      },
    },
    {
      id: 'universal_control',
      title: ucPointerLocked ? 'Stop Universal Control' : 'Start Universal Control Cursor',
      subtitle: 'Drive your Phone or TV directly with PC mouse & keyboard (Ctrl+Shift+U)',
      keywords: 'universal control mouse cursor accessibility keyboard',
      badge: 'Control',
      run: () => {
        if (ucPointerLocked) {
          return releaseUniversalControl();
        }
        setUiMode('advanced');
        activeTab = 'studio';
        setTimeout(() => {
          const pad = document.querySelector('.uc-pad') as HTMLElement | null;
          if (pad) engageUniversalControl(pad);
        }, 40);
      },
    },
    {
      id: 'webcam',
      title: status?.camera?.active ? 'Stop Continuity Camera' : 'Start Phone Webcam',
      subtitle: 'Stream Phone Camera2 feed into /dev/video10',
      keywords: 'camera webcam studio video',
      badge: 'Studio',
      run: () => toggleCamera(),
    },
    {
      id: 'mic',
      title: status?.mic?.active ? 'Stop Continuity Mic' : 'Start Phone Virtual Mic',
      subtitle: 'Stream Phone microphone to Ecosystem_Mic in PipeWire',
      keywords: 'mic microphone studio audio',
      badge: 'Studio',
      run: () => toggleMic(),
    },
    {
      id: 'audio_sink',
      title: status?.audio_sink?.active ? 'Stop Audio Sink' : 'Route PC Audio to Phone / TV',
      subtitle: 'Create Ecosystem_Audio PipeWire sink',
      keywords: 'audio speakers sound sink airplay',
      badge: 'Studio',
      run: () => toggleAudioSink(),
    },
    {
      id: 'sidecar',
      title: status?.display_stream?.active ? 'Stop Sidecar Display' : 'Start Sidecar Second Screen',
      subtitle: 'Stream KDE desktop over XDG ScreenCast portal',
      keywords: 'sidecar display screen mirror desktop',
      badge: 'Studio',
      run: () => toggleSidecarDisplay(),
    },
    {
      id: 'snap_photo',
      title: 'Take Photo from Phone',
      subtitle: 'Snap an upright photo straight to PC clipboard & Downloads',
      keywords: 'photo camera snap import',
      badge: 'Import',
      run: () => captureFromPhone('photo'),
    },
    {
      id: 'scan_doc',
      title: 'Scan Document from Phone',
      subtitle: 'High-contrast document scan to PC clipboard & Downloads',
      keywords: 'scan document ocr pdf photo',
      badge: 'Import',
      run: () => captureFromPhone('document'),
    },
    {
      id: 'doctor',
      title: 'Run Ecosystem Doctor',
      subtitle: 'Check PipeWire, v4l2loopback, firewall ports, portal & discovery',
      keywords: 'doctor health diagnostics firewall wifi check',
      badge: 'System',
      run: async () => {
        setUiMode('advanced');
        activeTab = 'security';
        await runDoctor();
      },
    },
    {
      id: 'wizard',
      title: 'Open 60-Second Setup Wizard',
      subtitle: 'Pair a new Phone or TV with QR/PIN and pick a preset',
      keywords: 'wizard setup qr pair onboard',
      badge: 'Setup',
      run: () => openWizard(),
    },
    {
      id: 'toggle_mode',
      title: uiMode === 'simple' ? 'Switch to Advanced Mode' : 'Switch to Simple Mode',
      subtitle: 'Show or simplify Continuity Studio & granular Security controls',
      keywords: 'simple advanced mode layout studio security',
      badge: 'View',
      run: () => toggleUiMode(),
    },
    {
      id: 'open_downloads',
      title: 'Open Ecosystem Downloads Folder',
      subtitle: '~/Downloads/Ecosystem',
      keywords: 'downloads folder files',
      badge: 'Files',
      run: () => openFolder(),
    },
    {
      id: 'scene_home',
      title: 'Scene: Home Mode',
      subtitle: 'Connect devices and enable clipboard sync on trusted LAN',
      keywords: 'scene home sync clipboard auto',
      badge: 'Scene',
      run: () => activateScene('home'),
    },
    {
      id: 'scene_movie',
      title: 'Scene: Movie Mode',
      subtitle: 'Switch directly to Android TV Remote & TV audio target',
      keywords: 'scene movie tv remote cinema audio',
      badge: 'Scene',
      run: () => activateScene('movie'),
    },
    {
      id: 'guest_remote',
      title: status?.guest_remote?.active ? 'Revoke Guest Web Remote' : 'Start 15-min Guest Web Remote',
      subtitle: 'Generate a temporary approval-gated browser touchpad QR for a friend',
      keywords: 'guest remote qr browser touchpad friend',
      badge: 'Guest',
      run: () => (status?.guest_remote?.active ? revokeGuestRemote() : startGuestRemote()),
    },
    {
      id: 'tv_voice_search',
      title:
        status?.tv_voice?.state === 'listening' || status?.tv_voice?.state === 'transcribing'
          ? 'Stop TV Voice Search'
          : 'TV Voice Search (Closest Mic)',
      subtitle: 'Speak using your Phone mic or closest PC mic to search YouTube/TV',
      keywords: 'voice search tv mic phone microphone speak arabic',
      badge: 'Voice',
      run: async () => {
        activeTarget = 'tv';
        activeTab = 'control';
        await toggleTvVoiceSearch();
      },
    },
  ]);

  const filteredPalette = $derived.by(() => {
    const q = paletteQuery.trim().toLowerCase();
    if (!q) return paletteCommands;
    const tokens = q.split(/\s+/).filter(Boolean);
    return paletteCommands.filter((cmd) => {
      const hay = `${cmd.title} ${cmd.subtitle} ${cmd.keywords} ${cmd.badge ?? ''}`.toLowerCase();
      return tokens.every((tok) => hay.includes(tok));
    });
  });

  function openPalette() {
    paletteQuery = '';
    paletteIdx = 0;
    showPalette = true;
    setTimeout(() => paletteInputEl?.focus(), 20);
  }

  async function executePaletteItem(cmd?: PaletteCommand) {
    const chosen = cmd ?? filteredPalette[paletteIdx] ?? filteredPalette[0];
    showPalette = false;
    if (chosen) {
      await chosen.run();
    }
  }

  let holdRepeatDelayTimer: ReturnType<typeof setTimeout> | null = null;
  let holdRepeatInterval: ReturnType<typeof setInterval> | null = null;
  let longPressTimer: ReturnType<typeof setTimeout> | null = null;
  let longPressFired = false;
  let longPressKeyActive: string | null = null;

  function stopHoldKey() {
    if (holdRepeatDelayTimer) {
      clearTimeout(holdRepeatDelayTimer);
      holdRepeatDelayTimer = null;
    }
    if (holdRepeatInterval) {
      clearInterval(holdRepeatInterval);
      holdRepeatInterval = null;
    }
  }

  function cancelLongPressKey() {
    if (longPressTimer) {
      clearTimeout(longPressTimer);
      longPressTimer = null;
    }
    longPressFired = false;
    longPressKeyActive = null;
  }

  function clearAllHoldTimers() {
    stopHoldKey();
    cancelLongPressKey();
  }

  async function sendKey(key: string, longPress = false) {
    try {
      await invoke('send_device_key', { target: activeTarget, key, longPress });
    } catch (err) {
      showToast(String(err));
    }
  }

  function startRepeatKey(key: string, e: PointerEvent) {
    if (e.pointerType === 'mouse' && e.button !== 0) return;
    e.preventDefault();
    clearAllHoldTimers();
    sendKey(key, false);
    holdRepeatDelayTimer = setTimeout(() => {
      holdRepeatDelayTimer = null;
      holdRepeatInterval = setInterval(() => {
        sendKey(key, false);
      }, 110);
    }, 320);
  }

  function startLongPressKey(key: string, label: string, e: PointerEvent) {
    if (e.pointerType === 'mouse' && e.button !== 0) return;
    e.preventDefault();
    clearAllHoldTimers();
    longPressKeyActive = key;
    longPressFired = false;
    longPressTimer = setTimeout(() => {
      longPressTimer = null;
      longPressFired = true;
      sendKey(key, true);
      showToast(`Long-pressed ${label}`);
    }, 500);
  }

  function endLongPressKey(key: string) {
    if (longPressKeyActive !== key) return;
    const fired = longPressFired;
    cancelLongPressKey();
    if (!fired) {
      sendKey(key, false);
    }
  }

  async function sendText() {
    const t = remoteText.trim();
    if (!t) return;
    try {
      await invoke('send_device_text', { target: activeTarget, text: t });
      remoteText = '';
      showToast(`Sent text to ${activeTarget === 'tv' ? 'Android TV' : 'Phone'}`);
    } catch (err) {
      showToast(String(err));
    }
  }

  async function launchApp(pkg: string, name: string) {
    try {
      await invoke('launch_device_app', { target: activeTarget, packageName: pkg });
      showToast(`Opening ${name}`);
    } catch (err) {
      showToast(String(err));
    }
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
    try {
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
    } catch (err) {
      showToast(String(err));
    }
    dragStart = null;
    setTimeout(refreshSnapshot, 320);
  }

  async function browseFile() {
    if (browsingFile) return;
    browsingFile = true;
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
      console.error('[Ecosystem] pick_local_file failed:', err);
      showToast(String(err));
    } finally {
      browsingFile = false;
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

  async function clearFinishedTransfers() {
    const removed = await invoke<number>('clear_finished_transfers');
    await refreshStatus();
    if (removed > 0) {
      showToast(`Cleared ${removed} finished transfer${removed === 1 ? '' : 's'}`);
    }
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

  async function controlTvMedia(action: string, volume: number | null = null) {
    try {
      await invoke('control_tv_media', { action, volume });
      setTimeout(() => {
        refreshStatus();
      }, 180);
    } catch (err) {
      showToast(String(err));
    }
  }

  function rmsToPct(db?: number | null): number {
    if (db === null || db === undefined || Number.isNaN(db)) return 0;
    return Math.round(Math.max(0, Math.min(100, ((db + 60) / 55) * 100)));
  }

  async function toggleTvVoiceSearch() {
    const st = status?.tv_voice?.state;
    try {
      if (st === 'listening' || st === 'transcribing') {
        await invoke('stop_tv_voice_search');
        showToast('Stopped TV Voice Search');
      } else {
        await invoke('start_tv_voice_search', { micMode: null, language: null });
        showToast('Listening on closest mic (Phone + PC)...');
      }
      await refreshStatus();
    } catch (err) {
      showToast(String(err));
    }
  }

  async function updateTvVoiceConfig(patch: {
    micMode?: string;
    autoDetectTv?: boolean;
    language?: string;
    pcMicConsent?: boolean;
  }) {
    try {
      await invoke('set_tv_voice_config', {
        micMode: patch.micMode ?? null,
        autoDetectTv: patch.autoDetectTv ?? null,
        language: patch.language ?? null,
        pcMicConsent: patch.pcMicConsent ?? null,
      });
      await refreshStatus();
    } catch (err) {
      showToast(String(err));
    }
  }

  async function submitManualTvVoice() {
    const q = tvVoiceManualQuery.trim();
    if (!q) return;
    try {
      const msg = await invoke<string>('submit_tv_voice_query', {
        query: q,
        appHint: null,
      });
      tvVoiceManualQuery = '';
      showToast(msg);
      await refreshStatus();
    } catch (err) {
      showToast(String(err));
    }
  }

  function formatDurationMs(ms?: number | null): string {
    if (ms === null || ms === undefined || ms < 0) return '';
    const totalSecs = Math.floor(ms / 1000);
    const hrs = Math.floor(totalSecs / 3600);
    const mins = Math.floor((totalSecs % 3600) / 60);
    const secs = totalSecs % 60;
    const pad = (n: number) => String(n).padStart(2, '0');
    return hrs > 0 ? `${hrs}:${pad(mins)}:${pad(secs)}` : `${mins}:${pad(secs)}`;
  }

  async function toggleAudioSink() {
    try {
      if (status?.audio_sink?.active) {
        await invoke('stop_audio_sink');
        showToast('PipeWire audio sink stopped');
      } else {
        const targetDeviceId = resolveTargetPeerId(audioTarget);
        await invoke('start_audio_sink', { target: audioTarget, targetDeviceId });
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
        const targetDeviceId = resolveTargetPeerId('phone');
        await invoke('start_continuity_camera', {
          facing: status?.camera?.facing ?? 'back',
          targetDeviceId,
        });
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
        const targetDeviceId = resolveTargetPeerId('phone');
        await invoke('start_continuity_mic', { targetDeviceId });
        showToast('Created "Ecosystem_Mic" virtual microphone — requesting Phone mic');
      }
      await refreshStatus();
    } catch (err) {
      showToast(String(err));
    }
  }

  async function toggleSidecarDisplay() {
    try {
      if (status?.display_stream?.active) {
        await invoke('stop_display_stream');
        showToast('Sidecar display stream stopped');
      } else {
        const targetDeviceId = resolveTargetPeerId('phone');
        await invoke('start_display_stream', { fps: 60, quality: 76, targetDeviceId });
        showToast('Sidecar 60 fps display streaming — open Sidecar Display on Phone');
      }
      await refreshStatus();
    } catch (err) {
      showToast(String(err));
    }
  }

  function requestPointerLockSafe(el?: HTMLElement | null) {
    if (!el) return;
    try {
      const res = el.requestPointerLock?.() as unknown as Promise<void> | undefined;
      if (res && typeof res.catch === 'function') {
        res.catch(() => {});
      }
    } catch {
      // Fallback relative tracking handles environments without pointer lock
    }
  }

  function mapPcMouseButton(btn: number): 'left' | 'right' | 'middle' {
    if (btn === 2) return 'right';
    if (btn === 1) return 'middle';
    return 'left';
  }

  function flushTvMouseDeltas() {
    if (Math.abs(tvMousePendingDx) > 0.05 || Math.abs(tvMousePendingDy) > 0.05) {
      const dx = tvMousePendingDx;
      const dy = tvMousePendingDy;
      tvMousePendingDx = 0;
      tvMousePendingDy = 0;
      invoke('send_device_mouse_move', { target: 'tv', dx, dy }).catch(() => {});
    }
  }

  function queueTvMouseDelta(dx: number, dy: number) {
    tvMousePendingDx += dx * tvMouseSensitivity;
    tvMousePendingDy += dy * tvMouseSensitivity;
    if (tvMouseFlushTimer !== null) return;
    flushTvMouseDeltas();
    tvMouseFlushTimer = setTimeout(() => {
      tvMouseFlushTimer = null;
      flushTvMouseDeltas();
    }, 8);
  }

  function releaseHeldTvButtons() {
    for (const btn of Array.from(tvMouseHeldButtons)) {
      tvMouseHeldButtons.delete(btn);
      invoke('send_device_mouse_click', { target: 'tv', button: btn, state: 'up' }).catch(() => {});
    }
  }

  function engageTvMouse(el?: HTMLElement) {
    const pad = el ?? tvMousePadEl;
    tvMouseActive = true;
    tvMouseLastX = null;
    tvMouseLastY = null;
    pad?.focus();
    requestPointerLockSafe(pad);
  }

  function releaseTvMouse() {
    if (tvMouseFlushTimer !== null) {
      clearTimeout(tvMouseFlushTimer);
      tvMouseFlushTimer = null;
    }
    flushTvMouseDeltas();
    releaseHeldTvButtons();
    if (tvMousePadEl && document.pointerLockElement === tvMousePadEl) {
      try {
        document.exitPointerLock?.();
      } catch {
        // Ignore if not locked
      }
    }
    tvMouseActive = false;
    tvMousePointerLocked = false;
    tvMouseLastX = null;
    tvMouseLastY = null;
  }

  async function hideTvMouse() {
    await invoke('hide_device_mouse', { target: 'tv' }).catch(() => {});
  }

  function onTvMouseMove(e: MouseEvent) {
    if (!tvMouseActive) return;
    let dx = 0;
    let dy = 0;
    if (tvMousePointerLocked) {
      dx = e.movementX;
      dy = e.movementY;
    } else {
      if (tvMouseLastX !== null && tvMouseLastY !== null) {
        dx = e.clientX - tvMouseLastX;
        dy = e.clientY - tvMouseLastY;
      }
      tvMouseLastX = e.clientX;
      tvMouseLastY = e.clientY;
    }
    if (dx !== 0 || dy !== 0) {
      queueTvMouseDelta(dx, dy);
    }
  }

  function onTvMouseDown(e: MouseEvent) {
    const el = e.currentTarget as HTMLElement;
    if (!tvMouseActive) {
      tvMouseLastX = e.clientX;
      tvMouseLastY = e.clientY;
      engageTvMouse(el);
      return;
    }
    e.preventDefault();
    el.focus();
    const button = mapPcMouseButton(e.button);
    tvMouseHeldButtons.add(button);
    flushTvMouseDeltas();
    invoke('send_device_mouse_click', { target: 'tv', button, state: 'down' }).catch(() => {});
  }

  function onTvMouseUp(e: MouseEvent) {
    if (!tvMouseActive) return;
    const button = mapPcMouseButton(e.button);
    if (!tvMouseHeldButtons.has(button)) return;
    tvMouseHeldButtons.delete(button);
    flushTvMouseDeltas();
    invoke('send_device_mouse_click', { target: 'tv', button, state: 'up' }).catch(() => {});
  }

  function onTvMouseWheel(e: WheelEvent) {
    if (!tvMouseActive) return;
    e.preventDefault();
    const scale = e.deltaMode === 1 ? 1.0 : 1 / 40;
    const dx = e.deltaX * scale;
    const dy = e.deltaY * scale;
    if (Math.abs(dx) > 0.01 || Math.abs(dy) > 0.01) {
      invoke('send_device_mouse_scroll', { target: 'tv', dx, dy }).catch(() => {});
    }
  }

  async function forwardCapturedKey(e: KeyboardEvent, target: 'phone' | 'tv'): Promise<boolean> {
    if (e.key === 'Escape') {
      return false;
    }
    e.preventDefault();
    if (e.key === 'ArrowUp') {
      await invoke('send_device_key', { target, key: 'DpadUp' });
    } else if (e.key === 'ArrowDown') {
      await invoke('send_device_key', { target, key: 'DpadDown' });
    } else if (e.key === 'ArrowLeft') {
      await invoke('send_device_key', { target, key: 'DpadLeft' });
    } else if (e.key === 'ArrowRight') {
      await invoke('send_device_key', { target, key: 'DpadRight' });
    } else if (e.key === 'Enter') {
      await invoke('send_device_key', { target, key: target === 'tv' ? 'Return' : 'DpadCenter' });
    } else if (e.key === 'Backspace') {
      await invoke('send_device_key', { target, key: target === 'tv' ? 'Backspace' : 'Back' });
    } else if (e.key === 'Home') {
      await invoke('send_device_key', { target, key: 'Home' });
    } else if (e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey) {
      await invoke('send_device_text', { target, text: e.key });
    }
    return true;
  }

  async function onTvMouseKeyDown(e: KeyboardEvent) {
    if (!tvMouseActive) return;
    const cont = await forwardCapturedKey(e, 'tv');
    if (!cont) {
      releaseTvMouse();
    }
  }

  async function engageUniversalControl(el?: HTMLElement) {
    ucPointerLocked = true;
    ucLastClientX = null;
    ucLastClientY = null;
    el?.focus();
    if (ucTarget === 'tv') {
      requestPointerLockSafe(el);
    }
    await invoke('set_universal_control', { active: true, target: ucTarget, edge: ucEdge });
    await invoke('universal_control_set_pos', { x: ucCursorX, y: ucCursorY });
    await refreshStatus();
  }

  async function releaseUniversalControl() {
    ucPointerLocked = false;
    ucDragStart = null;
    ucLastClientX = null;
    ucLastClientY = null;
    releaseHeldTvButtons();
    if (document.pointerLockElement?.classList.contains('uc-pad')) {
      try {
        document.exitPointerLock?.();
      } catch {}
    }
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
    if (ucTarget === 'tv') {
      const locked = !!document.pointerLockElement?.classList.contains('uc-pad');
      let dx = 0;
      let dy = 0;
      if (locked) {
        dx = e.movementX;
        dy = e.movementY;
      } else {
        if (ucLastClientX !== null && ucLastClientY !== null) {
          dx = e.clientX - ucLastClientX;
          dy = e.clientY - ucLastClientY;
        }
        ucLastClientX = e.clientX;
        ucLastClientY = e.clientY;
      }
      if (dx !== 0 || dy !== 0) {
        queueTvMouseDelta(dx, dy);
      }
      return;
    }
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
      ucLastClientX = e.clientX;
      ucLastClientY = e.clientY;
      await engageUniversalControl(el);
      return;
    }
    e.preventDefault();
    el.focus();
    if (ucTarget === 'tv') {
      const button = mapPcMouseButton(e.button);
      tvMouseHeldButtons.add(button);
      flushTvMouseDeltas();
      await invoke('send_device_mouse_click', { target: 'tv', button, state: 'down' });
      return;
    }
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
    if (!ucPointerLocked) return;
    if (ucTarget === 'tv') {
      const button = mapPcMouseButton(e.button);
      if (tvMouseHeldButtons.has(button)) {
        tvMouseHeldButtons.delete(button);
        flushTvMouseDeltas();
        await invoke('send_device_mouse_click', { target: 'tv', button, state: 'up' });
      }
      return;
    }
    if (!ucDragStart) return;
    const start = ucDragStart;
    ucDragStart = null;
    const { x, y } = mapUcCoords(e);
    ucCursorX = x;
    ucCursorY = y;
    const dist = Math.hypot(e.clientX - start.clientX, e.clientY - start.clientY);
    const dev = adbTargets.find((d) => d.target === ucTarget);
    const w = dev?.width ?? 1080;
    const h = dev?.height ?? 2400;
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
    if (ucTarget === 'tv') {
      const scale = e.deltaMode === 1 ? 1.0 : 1 / 40;
      const dx = e.deltaX * scale;
      const dy = e.deltaY * scale;
      if (Math.abs(dx) > 0.01 || Math.abs(dy) > 0.01) {
        await invoke('send_device_mouse_scroll', { target: 'tv', dx, dy });
      }
      return;
    }
    const dev = adbTargets.find((d) => d.target === ucTarget);
    const w = dev?.width ?? 1080;
    const h = dev?.height ?? 2400;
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
    const cont = await forwardCapturedKey(e, ucTarget);
    if (!cont) {
      await releaseUniversalControl();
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
      const targetDeviceId = resolveTargetPeerId('phone');
      await invoke('request_phone_capture', { mode, facing: 'back', targetDeviceId });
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
      const targetDeviceId = resolveTargetPeerId('phone');
      await invoke('request_phone_storage_list', { folder, limit: 40, targetDeviceId });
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
      const targetDeviceId = resolveTargetPeerId('phone');
      await invoke('pull_phone_storage_file', { folder, relPath, targetDeviceId });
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

  async function exportCircleBackup() {
    if (circleBackupPassphrase.length < 8) {
      showToast('Passphrase must be at least 8 characters');
      return;
    }
    try {
      circleBackupResult = await invoke<TrustCircleBackupResult>('export_trust_circle_backup', {
        passphrase: circleBackupPassphrase,
      });
      circleBackupPassphrase = '';
      showToast('Encrypted Trust Circle root backup saved (0600)');
    } catch (err) {
      showToast(String(err));
    }
  }

  async function copyCircleBundle() {
    if (!circleBackupResult?.bundle_json) return;
    await navigator.clipboard.writeText(circleBackupResult.bundle_json);
    showToast('Encrypted Trust Circle backup copied to clipboard');
  }

  async function restoreCircleBackup() {
    if (!circleRestoreJson.trim()) {
      showToast('Paste an encrypted Trust Circle backup JSON first');
      return;
    }
    try {
      await invoke('import_trust_circle_backup', {
        backupJson: circleRestoreJson,
        passphrase: circleRestorePassphrase,
      });
      circleRestorePassphrase = '';
      circleRestoreJson = '';
      circlePanelMode = 'none';
      await refreshStatus();
      showToast('Restored Trust Circle root key and broadcasted updated sync ✓');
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
    const voicePollTimer = setInterval(() => {
      const vst = status?.tv_voice?.state;
      if (
        vst === 'listening' ||
        vst === 'transcribing' ||
        vst === 'searching' ||
        status?.tv_voice?.pc_mic_recording
      ) {
        refreshStatus();
      }
    }, 350);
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
      if ((e.ctrlKey || e.metaKey) && !e.shiftKey && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        if (showPalette) {
          showPalette = false;
        } else {
          openPalette();
        }
        return;
      }
      if (e.key === 'Escape') {
        if (showPalette) {
          e.preventDefault();
          showPalette = false;
          return;
        }
        if (showWizard) {
          e.preventDefault();
          closeWizard(true);
          return;
        }
      }
      if (e.ctrlKey && e.shiftKey && e.key.toLowerCase() === 'm') {
        e.preventDefault();
        if (tvMouseActive) {
          releaseTvMouse();
        } else {
          invoke('toggle_tv_mouse_overlay').catch(() => {});
        }
        return;
      }
      if (e.ctrlKey && e.shiftKey && e.key.toLowerCase() === 'u') {
        e.preventDefault();
        if (ucPointerLocked) {
          releaseUniversalControl();
        } else {
          setUiMode('advanced');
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
    const onPointerLockChange = () => {
      const lockEl = document.pointerLockElement;
      const nowLocked = !!tvMousePadEl && lockEl === tvMousePadEl;
      if (tvMousePointerLocked && !nowLocked && tvMouseActive) {
        releaseTvMouse();
      } else {
        tvMousePointerLocked = nowLocked;
      }
      const nowUcLocked = !!lockEl && lockEl.classList.contains('uc-pad');
      if (ucOsPointerLocked && !nowUcLocked && ucPointerLocked) {
        releaseUniversalControl();
      }
      ucOsPointerLocked = nowUcLocked;
    };
    const onWindowBlur = () => {
      clearAllHoldTimers();
      releaseHeldTvButtons();
      if (tvMouseActive) {
        releaseTvMouse();
      }
    };
    window.addEventListener('keydown', onGlobalKey);
    window.addEventListener('pointerup', clearAllHoldTimers);
    window.addEventListener('pointercancel', clearAllHoldTimers);
    window.addEventListener('blur', onWindowBlur);
    document.addEventListener('pointerlockchange', onPointerLockChange);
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
    const unsubSystemTheme = subscribeSystemColorScheme(() => {
      if (themeConfig.mode === 'system') {
        applyThemeToDocument(themeConfig);
      }
    });
    return () => {
      unsubSystemTheme();
      clearAllHoldTimers();
      clearInterval(timer);
      clearInterval(voicePollTimer);
      clearInterval(camTimer);
      window.removeEventListener('keydown', onGlobalKey);
      window.removeEventListener('pointerup', clearAllHoldTimers);
      window.removeEventListener('pointercancel', clearAllHoldTimers);
      window.removeEventListener('blur', onWindowBlur);
      document.removeEventListener('pointerlockchange', onPointerLockChange);
      if (unlistenDrop) unlistenDrop();
    };
  });
</script>

{#snippet permissionPresetRow(peer: PairedPeer)}
  <div class="preset-row" role="group" aria-label="Permission presets">
    <span class="preset-label">Presets:</span>
    <button class="preset-chip" onclick={() => applyPreset(peer.device_id, 'remote')}>Remote only</button>
    <button class="preset-chip" onclick={() => applyPreset(peer.device_id, 'everyday')}>Everyday</button>
    <button class="preset-chip" onclick={() => applyPreset(peer.device_id, 'everything')}>Everything</button>
  </div>
{/snippet}

{#snippet activityAndClipboardSection()}
  <section class="hub-bottom">
    <!-- Recent Activity Feed (Transfers & Handoffs) -->
    <div class="surface-card">
      <div class="card-top">
        <h3>{msg('feed.title')}</h3>
        <div class="pill-row">
          {#if (status?.recent_handoffs?.length ?? 0) > 0}
            <button class="btn-soft" onclick={async () => { await invoke('clear_handoffs'); await refreshStatus(); }}>Clear Links</button>
          {/if}
          <button class="btn-soft" onclick={openFolder}>Downloads</button>
        </div>
      </div>

      {#if (status?.active_transfers?.length ?? 0) === 0 && (status?.recent_handoffs?.length ?? 0) === 0 && receivedFiles.length === 0}
        <p class="muted-copy">{msg('feed.empty')}</p>
      {:else}
        <div class="files-list">
          {#if status?.active_transfers}
            {#each status.active_transfers.slice(0, 4) as t}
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
                      <button class="btn-revoke-pill" onclick={() => cancelTransfer(t.transfer_id)}>Cancel</button>
                    {:else if t.state.toLowerCase() === 'completed'}
                      {#if t.saved_path}
                        <button class="btn-teal-sm" onclick={() => openDownloadedPath(t.saved_path!)}>Open</button>
                      {/if}
                      <button
                        class="btn-soft"
                        onclick={() => {
                          if (t.saved_path) {
                            selectedFilePath = t.saved_path;
                            sendFileTo('phone');
                          } else {
                            activeTab = 'files';
                          }
                        }}
                      >Resend</button>
                    {:else}
                      <button class="btn-soft" onclick={() => (activeTab = 'files')}>Retry</button>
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
          {/if}

          {#if status?.recent_handoffs}
            {#each status.recent_handoffs.slice(0, 4) as h}
              <div class="file-item">
                <div style="min-width: 0; flex: 1;">
                  <strong class="clip-preview">{h.title || h.url || h.text || 'Shared Activity'}</strong>
                  <div class="file-meta">
                    Handoff · {new Date(h.timestamp).toLocaleTimeString()}
                  </div>
                </div>
                <div class="pill-row">
                  {#if h.url}
                    <button class="btn-teal-sm" onclick={() => openHandoff(h.url!)}>Open</button>
                    <button
                      class="btn-soft"
                      onclick={async () => {
                        await invoke('send_handoff_url', { url: h.url!, title: h.title ?? null });
                        showToast('Link pushed back to Phone ✓');
                      }}
                    >Resend</button>
                  {/if}
                </div>
              </div>
            {/each}
          {/if}

          {#if receivedFiles.length > 0 && (status?.active_transfers?.length ?? 0) === 0}
            {#each receivedFiles.slice(0, 4) as f}
              <div class="file-item">
                <div style="min-width: 0; flex: 1;">
                  <strong class="clip-preview">{f.name}</strong>
                  <div class="file-meta">{formatBytes(f.size_bytes)} · Saved in Downloads</div>
                </div>
                <div class="pill-row">
                  <button class="btn-teal-sm" onclick={() => openDownloadedPath(f.path)}>Open</button>
                  <button class="btn-soft" onclick={() => { selectedFilePath = f.path; droppedPaths = [f.path]; }}>Resend</button>
                </div>
              </div>
            {/each}
          {/if}
        </div>
      {/if}
    </div>

    <!-- Clipboard History with Pinning -->
    <div class="surface-card">
      <div class="card-top">
        <h3>{msg('clip.title')}</h3>
        {#if (status?.clipboard_history?.length ?? 0) > 0}
          <button class="btn-soft" onclick={clearUnpinnedClipboard}>{msg('clip.clear')}</button>
        {/if}
      </div>

      {#if !status?.clipboard_history || status.clipboard_history.length === 0}
        <p class="muted-copy">{msg('clip.empty')}</p>
      {:else}
        <div class="files-list">
          {#each status.clipboard_history.slice(0, 8) as item}
            <div class="clip-row" class:pinned={item.pinned}>
              <div style="min-width: 0; flex: 1;">
                <div class="clip-preview">
                  {item.pinned ? '📌 ' : ''}{item.preview}
                </div>
                <div class="file-meta">
                  {item.source === 'pc' ? 'This PC' : 'Remote'} · {new Date(item.timestamp).toLocaleTimeString()}
                </div>
              </div>
              <div class="pill-row">
                <button
                  class="perm-pill"
                  class:on={item.pinned}
                  onclick={() => togglePinClipboard(item.id)}
                  title={item.pinned ? 'Unpin' : 'Pin forever'}
                >
                  {item.pinned ? msg('clip.pinned') : msg('clip.pin')}
                </button>
                <button class="btn-soft" onclick={() => applyClipboardItem(item, false)}>{msg('clip.copy')}</button>
                <button class="btn-primary-sm" onclick={() => applyClipboardItem(item, true)}>{msg('clip.resend')}</button>
                {#if item.is_url && item.text_payload}
                  <button class="btn-teal-sm" onclick={() => openHandoff(item.text_payload!)}>{msg('clip.open')}</button>
                {/if}
              </div>
            </div>
          {/each}
        </div>
      {/if}
    </div>
  </section>
{/snippet}

<div class="shell">
  <!-- Material 3 Expressive Navigation Rail -->
  <nav class="rail" aria-label="Main">
    <button class="rail-item" class:active={activeTab === 'hub'} onclick={() => (activeTab = 'hub')}>
      <span class="rail-pill">
        <svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M3 11l9-8 9 8v9a1 1 0 0 1-1 1h-5v-6H9v6H4a1 1 0 0 1-1-1z" />
        </svg>
      </span>
      <span>{msg('nav.hub')}</span>
    </button>

    <button class="rail-item" class:active={activeTab === 'control'} onclick={() => (activeTab = 'control')}>
      <span class="rail-pill">
        <svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <rect x="3" y="5" width="18" height="14" rx="3" />
          <path d="M3 15h18" />
        </svg>
      </span>
      <span>{msg('nav.control')}</span>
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
      <span>{msg('nav.files')}</span>
    </button>

    {#if uiMode === 'advanced'}
      <button class="rail-item" class:active={activeTab === 'studio'} onclick={() => (activeTab = 'studio')}>
        <span class="rail-pill">
          <svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
            <path d="M15 10l4.553-2.276A1 1 0 0 1 21 8.618v6.764a1 1 0 0 1-1.447.894L15 14v-4z" />
            <rect x="3" y="6" width="12" height="12" rx="2.5" />
          </svg>
        </span>
        <span>{msg('nav.studio')}</span>
      </button>

      <button class="rail-item" class:active={activeTab === 'security'} onclick={() => (activeTab = 'security')}>
        <span class="rail-pill">
          <svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
            <path d="M12 3l8 3v6c0 5-3.5 8-8 9-4.5-1-8-4-8-9V6z" />
          </svg>
        </span>
        <span>{msg('nav.security')}</span>
      </button>
    {/if}

    <div class="rail-spacer"></div>

    <button
      class="rail-item"
      class:active={uiMode === 'advanced'}
      onclick={toggleUiMode}
      title="Switch between Simple Mode (4 big actions) and Advanced Mode (Studio & Security)"
    >
      <span class="rail-pill">
        <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M4 21v-7M4 10V3M12 21v-9M12 8V3M20 21v-5M20 12V3M1 14h6M9 8h6M17 16h6" />
        </svg>
      </span>
      <span>{uiMode === 'simple' ? msg('mode.advanced') : msg('mode.simple')}</span>
    </button>
  </nav>

  <!-- Main Workspace -->
  <main class="workspace">
    {#if status?.tv_voice?.pc_mic_recording}
      <div class="pc-mic-banner" role="status" aria-live="polite">
        <div class="pc-mic-banner-left">
          <span class="rec-dot" aria-hidden="true"></span>
          <strong>PC MICROPHONE ACTIVE · TV Voice Search</strong>
          <div class="meter-track" style="width: 110px;">
            <div class="meter-fill rec" style={`width:${rmsToPct(status.tv_voice.pc_rms_db)}%`}></div>
          </div>
          <span class="file-meta">
            {typeof status.tv_voice.pc_rms_db === 'number'
              ? `${status.tv_voice.pc_rms_db.toFixed(0)} dBFS`
              : 'Listening'}
          </span>
        </div>
        <button class="btn-coral-sm" onclick={toggleTvVoiceSearch}>⏹ Stop Mic</button>
      </div>
    {/if}

    {#if activeTab === 'hub'}
      <header class="hero">
        <div>
          <div class="eyebrow">{msg('hero.eyebrow')}</div>
          <h1><span style="white-space: pre-line">{activeDeviceCount()} {msg('hero.title.suffix')}</span></h1>
        </div>
        <div class="hero-actions" style="flex-wrap: wrap; align-items: center;">
          <div class="mode-seg" role="group" aria-label="Scenes">
            <button class="mode-btn" onclick={() => activateScene('home')} title={msg('scene.home.tip')}>
              {msg('scene.home')}
            </button>
            <button class="mode-btn" onclick={() => activateScene('movie')} title={msg('scene.movie.tip')}>
              {msg('scene.movie')}
            </button>
          </div>
          <div class="mode-seg" role="group" aria-label={msg('lang.label')}>
            {#each ['en', 'fr', 'ar'] as loc}
              <button
                class="mode-btn"
                class:active={locale === loc}
                onclick={() => setLocale(loc as Locale)}
              >{loc.toUpperCase()}</button>
            {/each}
          </div>
          <div class="mode-seg" role="group" aria-label="Theme mode">
            {#each ['system', 'light', 'dark'] as tm}
              <button
                class="mode-btn"
                class:active={themeConfig.mode === tm}
                onclick={() => setThemeMode(tm as ThemeMode)}
                title={`Theme: ${tm}`}
              >{tm === 'system' ? 'Auto' : tm === 'light' ? '☀' : '☾'}</button>
            {/each}
          </div>
          <button
            class="btn-soft"
            style="height: 48px; border-radius: 24px;"
            onclick={() => invoke('toggle_desktop_widget')}
            title="Toggle Desktop Companion Widget (Ctrl+Shift+E)"
          >
            Widget
          </button>
          <button
            class="btn-soft"
            style="height: 48px; border-radius: 24px;"
            onclick={openPalette}
            title="Open Command Palette (Ctrl+K)"
          >
            {msg('hero.palette')}
          </button>
          <button
            class="btn-soft"
            style="height: 48px; border-radius: 24px;"
            onclick={openWizard}
          >
            {msg('hero.wizard')}
          </button>
          <div class="mode-seg" role="group" aria-label="Interface complexity">
            <button
              class="mode-btn"
              class:active={uiMode === 'simple'}
              onclick={() => setUiMode('simple')}
            >{msg('mode.simple')}</button>
            <button
              class="mode-btn"
              class:active={uiMode === 'advanced'}
              onclick={() => setUiMode('advanced')}
            >{msg('mode.advanced')}</button>
          </div>
          {#if uiMode === 'advanced'}
            <button
              class="btn-secondary-xl"
              onclick={() => {
                const p = selectedPeer();
                if (p) revokePeer(p);
                else activeTab = 'security';
              }}
            >
              {msg('hero.revoke')}
            </button>
          {/if}
          <button class="btn-primary-xl" onclick={enablePairingMode}>
            {msg('hero.pair')}
          </button>
        </div>
      </header>

      {#if status?.guest_remote?.pending_approval}
        <div class="coral-panel">
          <div class="coral-eyebrow">{msg('guest.title')}</div>
          <h2 class="coral-heading">
            {status.guest_remote.guest_name} ({status.guest_remote.pending_ip}) requests browser touchpad access
          </h2>
          <div class="coral-actions">
            <button class="btn-coral-solid" onclick={() => approveGuestRemote(true)}>{msg('guest.approve')}</button>
            <button class="btn-coral-white" onclick={() => approveGuestRemote(false)}>{msg('guest.deny')}</button>
          </div>
        </div>
      {/if}

      {#if uiMode === 'simple'}
        <!-- Simple Mode: 4 Big Material 3 Expressive Action Cards -->
        <section class="simple-actions-grid" aria-label="Quick actions">
          <div
            class="hero-action action-send"
            role="button"
            tabindex="0"
            onclick={pickAndDrop}
            onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') pickAndDrop(); }}
          >
            <div class="hero-action-eyebrow">{msg('action.send.eyebrow')}</div>
            <div class="hero-action-title">{msg('action.send.title')}</div>
            <div class="hero-action-sub">{msg('action.send.sub')}</div>
            <div class="quick-actions-row">
              <button class="qa-chip" onclick={(e) => { e.stopPropagation(); pickAndSendFile('phone'); }}>To Phone</button>
              <button class="qa-chip" onclick={(e) => { e.stopPropagation(); pickAndSendFile('tv'); }}>To TV</button>
            </div>
          </div>

          <div
            class="hero-action action-control"
            role="button"
            tabindex="0"
            onclick={() => (activeTab = 'control')}
            onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') activeTab = 'control'; }}
          >
            <div class="hero-action-eyebrow">{msg('action.control.eyebrow')}</div>
            <div class="hero-action-title">{msg('action.control.title')}</div>
            <div class="hero-action-sub">{msg('action.control.sub')}</div>
            <div class="quick-actions-row">
              <button class="qa-chip" onclick={(e) => { e.stopPropagation(); activeTarget = 'tv'; activeTab = 'control'; }}>TV Remote</button>
              <button class="qa-chip" onclick={(e) => { e.stopPropagation(); setUiMode('advanced'); activeTab = 'studio'; }}>Phone Cursor</button>
            </div>
          </div>

          <div
            class="hero-action action-cast"
            role="button"
            tabindex="0"
            onclick={castSmart}
            onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') castSmart(); }}
          >
            <div class="hero-action-eyebrow">{msg('action.cast.eyebrow')}</div>
            <div class="hero-action-title">{msg('action.cast.title')}</div>
            <div class="hero-action-sub">{msg('action.cast.sub')}</div>
            <div class="quick-actions-row">
              <button class="qa-chip" onclick={(e) => { e.stopPropagation(); castClipboardLink(); }}>Clipboard Link</button>
              <button class="qa-chip" onclick={(e) => { e.stopPropagation(); browseFile().then(() => { if (selectedFilePath.trim()) castFile(selectedFilePath); }); }}>Pick Media</button>
            </div>
          </div>

          <div
            class="hero-action action-find"
            role="button"
            tabindex="0"
            onclick={() => toggleRingDevice('phone')}
            onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') toggleRingDevice('phone'); }}
          >
            <div class="hero-action-eyebrow">{msg('action.find.eyebrow')}</div>
            <div class="hero-action-title">{ringingTarget === 'phone' ? msg('action.find.ringing') : msg('action.find.title')}</div>
            <div class="hero-action-sub">
              {ringingTarget === 'phone' ? msg('action.find.sub_ringing') : msg('action.find.sub')}
            </div>
            <div class="quick-actions-row">
              <button class="qa-chip" onclick={(e) => { e.stopPropagation(); toggleRingDevice('phone'); }}>
                {ringingTarget === 'phone' ? 'Stop Phone' : 'Ring Phone'}
              </button>
              <button class="qa-chip" onclick={(e) => { e.stopPropagation(); toggleRingDevice('tv'); }}>
                {ringingTarget === 'tv' ? 'Stop TV' : 'Ping TV'}
              </button>
            </div>
          </div>
        </section>

        {#if (status?.pending_pairs?.length ?? 0) > 0 || status?.pairing_open}
          {@const req = status?.pending_pairs?.[0]}
          <div class="coral-panel">
            {#if req}
              <div class="coral-eyebrow">PAIRING CONFIRMATION</div>
              <h2 class="coral-heading">{req.device_name} wants to pair — matches {formatAuthCode(req.auth_code)}?</h2>
              <div class="coral-actions">
                <button class="btn-coral-solid" onclick={() => resolvePendingPair(req, true)}>Approve</button>
                <button class="btn-coral-white" onclick={() => resolvePendingPair(req, false)}>Deny</button>
              </div>
            {:else if status?.pairing_open}
              <div class="pair-open-grid">
                <div>
                  <div class="coral-eyebrow">PAIRING WINDOW · {formatCountdown(status.pairing_remaining_secs)} LEFT</div>
                  <div class="code-giant">{status.pairing_pin}</div>
                  <div class="coral-meta">{status.ip}:{status.ws_port} · FP {formatFp(status.fingerprint)}</div>
                </div>
                {#if qrDataUrl}
                  <div class="qr-pill">
                    <img src={qrDataUrl} alt="Pairing QR" width="110" height="110" />
                  </div>
                {/if}
                <div class="pill-row">
                  <button class="btn-coral-solid" onclick={copyPairingUri}>{copiedUri ? 'Copied!' : 'Copy Pair Link'}</button>
                  <button class="btn-coral-white" onclick={disablePairingMode}>Close</button>
                </div>
              </div>
            {/if}
          </div>
        {/if}
      {/if}

      <!-- 3 Expressive Device Cards with Organic Blobs -->
      <section class="device-grid">
        <div class="device-card card-indigo">
          <div class="blob blob-pc">
            <svg width="34" height="34" viewBox="0 0 24 24" fill="none" stroke="var(--m3-on-primary-container)" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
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
            <svg width="34" height="34" viewBox="0 0 24 24" fill="none" stroke="var(--md-sys-color-on-tertiary)" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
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
            <svg width="34" height="34" viewBox="0 0 24 24" fill="none" stroke="var(--md-sys-color-on-secondary)" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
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

      {#snippet hubNowPlayingCards()}
        {#if (status?.current_media && status.current_media.status !== 'stopped') || (status?.tv_media && status.tv_media.status !== 'stopped') || (status?.phone_media && status.phone_media.status !== 'stopped')}
          <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
          <div
            class="surface-card continuity-card"
            role="region"
            aria-label="Slideable Now Playing across PC, Android TV, and Phone"
            style={`grid-column: 1 / -1; cursor: grab; transform: translateY(${hubNpDragOffset}px); transition: transform 150ms ease-out;`}
            onpointerdown={onHubNpPointerDown}
            onpointermove={onHubNpPointerMove}
            onpointerup={onHubNpPointerUp}
          >
            <div class="card-top" style="margin-bottom: 6px;">
              <div class="eyebrow">NOW PLAYING · SLIDE UP / DOWN</div>
              <div class="pill-row">
                <button class="btn-soft" onclick={toggleHubNpCollapsed} title={hubNpCollapsed ? 'Expand' : 'Collapse'}>
                  {hubNpCollapsed ? 'Expand' : 'Collapse'}
                </button>
                <button class="btn-soft" onclick={toggleHubNpPosition} title={hubNpAtBottom ? 'Move up' : 'Move down'}>
                  {hubNpAtBottom ? '↑ Top' : '↓ Bottom'}
                </button>
              </div>
            </div>

            {#if !hubNpCollapsed}
              <div style="display: flex; flex-direction: column; gap: 10px;">
                {#if status?.current_media && status.current_media.status !== 'stopped'}
                  <div class="card-top">
                    <div style="min-width: 0;">
                      <div class="eyebrow">PC · {status.current_media.player.toUpperCase()}</div>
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
                {/if}

                {#if status?.tv_media && status.tv_media.status !== 'stopped'}
                  <div class="card-top">
                    <div style="min-width: 0; flex: 1;">
                      <div class="eyebrow">
                        ANDROID TV · {status.tv_media.player.toUpperCase()} · {status.tv_media.status.toUpperCase()}
                      </div>
                      <strong class="media-title" dir="auto">{status.tv_media.title}</strong>
                      {#if status.tv_media.artist}
                        <div class="file-meta" dir="auto">{status.tv_media.artist}</div>
                      {/if}
                    </div>
                    <div class="pill-row">
                      <button class="btn-soft" onclick={() => controlTvMedia('previous')}>⏮</button>
                      <button class="btn-primary-sm" onclick={() => controlTvMedia('play_pause')}>
                        {status.tv_media.status === 'playing' ? 'Pause' : 'Play'}
                      </button>
                      <button class="btn-soft" onclick={() => controlTvMedia('next')}>⏭</button>
                      <button class="btn-soft" onclick={() => controlTvMedia('volume_mute')}>
                        {status.tv_media.muted ? 'Unmute' : 'Mute'}
                      </button>
                      <button
                        class="btn-soft"
                        onclick={() => { activeTarget = 'tv'; activeTab = 'control'; }}
                      >Remote</button>
                    </div>
                  </div>
                {/if}

                {#if status?.phone_media && status.phone_media.status !== 'stopped'}
                  <div class="card-top">
                    <div style="min-width: 0; flex: 1;">
                      <div class="eyebrow">
                        PHONE · {status.phone_media.player.toUpperCase()} · {status.phone_media.status.toUpperCase()}
                      </div>
                      <strong class="media-title" dir="auto">{status.phone_media.title}</strong>
                      {#if status.phone_media.artist}
                        <div class="file-meta" dir="auto">{status.phone_media.artist}</div>
                      {/if}
                    </div>
                    <div class="pill-row">
                      <button class="btn-soft" onclick={() => invoke('control_phone_media', { action: 'previous', volume: null })}>⏮</button>
                      <button class="btn-primary-sm" onclick={() => invoke('control_phone_media', { action: 'play_pause', volume: null })}>
                        {status.phone_media.status === 'playing' ? 'Pause' : 'Play'}
                      </button>
                      <button class="btn-soft" onclick={() => invoke('control_phone_media', { action: 'next', volume: null })}>⏭</button>
                    </div>
                  </div>
                {/if}
              </div>
            {/if}
          </div>
        {/if}
      {/snippet}

      <!-- Continuity Bar: Handoff URLs + Slideable Now Playing -->
      <section class="continuity-strip">
        {#if !hubNpAtBottom}
          {@render hubNowPlayingCards()}
        {/if}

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

        {#if hubNpAtBottom}
          {@render hubNowPlayingCards()}
        {/if}
      </section>

      <!-- Bottom Split (Advanced Mode only) + Activity Feed & Clipboard History -->
      {#if uiMode === 'advanced'}
        <section class="hub-bottom">
          <div class="surface-card">
            {#if selectedPeer()}
              {@const peer = selectedPeer()!}
              <h2>{peer.device_name} can…</h2>
              {@render permissionPresetRow(peer)}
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
      {/if}

      {@render activityAndClipboardSection()}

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

      {#if activeTarget === 'tv' && status?.tv_voice}
        {@const tvv = status.tv_voice}
        {@const voiceBusy = tvv.state === 'listening' || tvv.state === 'transcribing' || tvv.state === 'searching'}
        <div class="surface-card tv-voice-card" class:listening={voiceBusy}>
          <div class="tv-media-head">
            <div style="min-width: 0; flex: 1;">
              <div class="eyebrow">
                <span class="tv-status-pill" class:playing={voiceBusy}>
                  {tvv.state.toUpperCase()}
                </span>
                <span>TV VOICE SEARCH · CLOSEST MIC</span>
                {#if tvv.active_mic}
                  <span>· {tvv.active_mic.toUpperCase()} MIC</span>
                {/if}
              </div>
              {#if tvv.partial_transcript}
                <strong class="media-title" dir="auto">{tvv.partial_transcript}</strong>
              {:else if tvv.last_query}
                <strong class="media-title" dir="auto">Last search: {tvv.last_query}</strong>
              {:else}
                <strong class="media-title">Speak into Phone or PC mic — automatically searches Android TV</strong>
              {/if}
              {#if tvv.last_error}
                <div class="file-meta" style="color: var(--md-sys-color-error);">{tvv.last_error}</div>
              {/if}
            </div>
            <button
              class={voiceBusy ? 'btn-soft' : 'btn-primary-sm'}
              onclick={toggleTvVoiceSearch}
            >
              {voiceBusy ? '⏹ Stop Listening' : '🎤 Voice Search'}
            </button>
          </div>

          <div class="tv-voice-controls">
            <div class="mode-seg" role="group" aria-label="Voice microphone source">
              {#each [
                { id: 'auto', label: 'Auto (Closest)' },
                { id: 'phone', label: 'Phone Mic' },
                { id: 'pc', label: 'PC Mic' },
              ] as opt}
                <button
                  class="mode-btn"
                  class:active={tvv.mic_mode === opt.id}
                  onclick={() => updateTvVoiceConfig({ micMode: opt.id })}
                >{opt.label}</button>
              {/each}
            </div>

            <div class="mode-seg" role="group" aria-label="Voice language">
              {#each [
                { id: 'auto', label: 'Auto' },
                { id: 'ar', label: 'AR' },
                { id: 'fr', label: 'FR' },
                { id: 'en', label: 'EN' },
              ] as lang}
                <button
                  class="mode-btn"
                  class:active={tvv.language === lang.id}
                  onclick={() => updateTvVoiceConfig({ language: lang.id })}
                >{lang.label}</button>
              {/each}
            </div>

            <button
              class="btn-soft"
              class:active-chip={tvv.auto_detect_tv}
              onclick={() => updateTvVoiceConfig({ autoDetectTv: !tvv.auto_detect_tv })}
            >
              {tvv.auto_detect_tv ? '✓ Auto-listen on TV' : 'Auto-listen on TV'}
            </button>

            <button
              class="btn-soft"
              class:active-chip={tvv.pc_mic_consent}
              onclick={() => updateTvVoiceConfig({ pcMicConsent: !tvv.pc_mic_consent })}
            >
              {tvv.pc_mic_consent ? '✓ Allow PC Mic' : 'Allow PC Mic (Off)'}
            </button>
          </div>

          {#if tvv.mic_mode !== 'phone' && !tvv.pc_mic_consent}
            <div class="file-meta" style="margin-top: 8px; color: var(--m3-coral);">
              Enable "Allow PC Mic" to use this PC's microphone (otherwise Phone Mic only).
            </div>
          {/if}

          {#if voiceBusy}
            <div class="tv-voice-meters">
              <div class="meter-row">
                <span>Phone Mic</span>
                <div class="meter-track"><div class="meter-fill" style={`width:${rmsToPct(tvv.phone_rms_db)}%`}></div></div>
              </div>
              <div class="meter-row">
                <span>PC Mic</span>
                <div class="meter-track"><div class="meter-fill" style={`width:${rmsToPct(tvv.pc_rms_db)}%`}></div></div>
              </div>
            </div>
          {/if}

          <form class="text-send-row" style="margin-top: 10px;" onsubmit={(e) => { e.preventDefault(); submitManualTvVoice(); }}>
            <input
              type="text"
              dir="auto"
              bind:value={tvVoiceManualQuery}
              placeholder="Or type quick TV voice search (YouTube, Netflix, Spotify, Arabic supported)..."
            />
            <button type="submit" class="btn-soft">Search TV</button>
          </form>
        </div>
      {/if}

      {#if activeTarget === 'tv' && status?.tv_media}
        {@const tvm = status.tv_media}
        {@const tvVolPct = tvVolDraft ?? Math.round((tvm.volume ?? 0) * 100)}
        <div class="surface-card tv-media-card">
          <div class="tv-media-head">
            <div style="min-width: 0; flex: 1;">
              <div class="eyebrow">
                <span class="tv-status-pill" class:playing={tvm.status === 'playing'}>
                  {tvm.status === 'playing' ? 'PLAYING' : tvm.status === 'paused' ? 'PAUSED' : 'IDLE'}
                </span>
                <span>{tvm.player}</span>
                {#if formatDurationMs(tvm.position_ms)}
                  <span>· {formatDurationMs(tvm.position_ms)}</span>
                {/if}
              </div>
              {#if tvm.status !== 'stopped' && tvm.title}
                <strong class="media-title" dir="auto">{tvm.title}</strong>
                {#if tvm.artist || tvm.album}
                  <div class="file-meta" dir="auto">
                    {[tvm.artist, tvm.album].filter(Boolean).join(' · ')}
                  </div>
                {/if}
              {:else}
                <strong class="media-title">Android TV Ready</strong>
                <div class="file-meta">Start a video or music app on TV to manage live playback here</div>
              {/if}
            </div>
            {#if tvm.status !== 'stopped'}
              <div class="pill-row">
                <button class="btn-soft" title="Previous" onclick={() => controlTvMedia('previous')}>⏮</button>
                <button
                  class="btn-soft"
                  title="Hold to rewind"
                  onpointerdown={(e) => startRepeatKey('MediaRewind', e)}
                  onpointerup={stopHoldKey}
                  onpointerleave={stopHoldKey}
                  onpointercancel={stopHoldKey}
                  onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); sendKey('MediaRewind', false); } }}
                >⏪</button>
                <button
                  class="btn-primary-sm"
                  onclick={() => controlTvMedia('play_pause')}
                >{tvm.status === 'playing' ? '⏸ Pause' : '▶ Play'}</button>
                <button
                  class="btn-soft"
                  title="Hold to fast-forward"
                  onpointerdown={(e) => startRepeatKey('MediaFastForward', e)}
                  onpointerup={stopHoldKey}
                  onpointerleave={stopHoldKey}
                  onpointercancel={stopHoldKey}
                  onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); sendKey('MediaFastForward', false); } }}
                >⏩</button>
                <button class="btn-soft" title="Next" onclick={() => controlTvMedia('next')}>⏭</button>
                <button class="btn-soft" title="Stop" onclick={() => controlTvMedia('stop')}>⏹</button>
              </div>
            {/if}
          </div>

          {#if tvm.volume !== undefined && tvm.volume !== null}
            <div class="tv-vol-row">
              <button class="btn-soft" onclick={() => controlTvMedia('volume_mute')}>
                {tvm.muted ? '🔇 Muted' : '🔊 TV Vol'}
              </button>
              <input
                class="tv-vol-slider"
                type="range"
                min="0"
                max="100"
                step="1"
                value={tvVolPct}
                aria-label="Android TV volume"
                oninput={(e) => {
                  tvVolDraft = Number((e.currentTarget as HTMLInputElement).value);
                }}
                onchange={(e) => {
                  const pct = Number((e.currentTarget as HTMLInputElement).value);
                  tvVolDraft = null;
                  controlTvMedia('set_volume', pct / 100);
                }}
              />
              <span class="tv-vol-pct">{tvVolPct}%</span>
            </div>
          {/if}
        </div>
      {/if}

      <div class="control-layout">
        <div class="surface-card">
          <div class="card-top">
            <h3>{activeTarget === 'tv' ? (tvDevice()?.model ?? 'Android TV') : (phoneDevice()?.model ?? 'Pixel Phone')}</h3>
            <div class="pill-row">
              {#if activeTarget === 'tv'}
                <button
                  class={tvMouseActive ? 'btn-coral-sm' : 'btn-soft'}
                  onclick={() => (tvMouseActive ? releaseTvMouse() : engageTvMouse())}
                >
                  {tvMouseActive ? 'Stop PC Mouse' : '🖱️ PC Mouse'}
                </button>
              {/if}
              <button class="btn-primary-sm" onclick={openMirror}>60fps Live Mirror</button>
            </div>
          </div>

          <div class="dpad-cluster">
            <div></div>
            <button
              class="key-circle"
              onpointerdown={(e) => startRepeatKey('DpadUp', e)}
              onpointerup={stopHoldKey}
              onpointerleave={stopHoldKey}
              onpointercancel={stopHoldKey}
              onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); sendKey('DpadUp', false); } }}
            >▲</button>
            <div></div>
            <button
              class="key-circle"
              onpointerdown={(e) => startRepeatKey('DpadLeft', e)}
              onpointerup={stopHoldKey}
              onpointerleave={stopHoldKey}
              onpointercancel={stopHoldKey}
              onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); sendKey('DpadLeft', false); } }}
            >◀</button>
            <button
              class="key-ok"
              onpointerdown={(e) => startLongPressKey('DpadCenter', 'OK', e)}
              onpointerup={() => endLongPressKey('DpadCenter')}
              onpointerleave={cancelLongPressKey}
              onpointercancel={cancelLongPressKey}
              onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); sendKey('DpadCenter', e.shiftKey); } }}
            >OK</button>
            <button
              class="key-circle"
              onpointerdown={(e) => startRepeatKey('DpadRight', e)}
              onpointerup={stopHoldKey}
              onpointerleave={stopHoldKey}
              onpointercancel={stopHoldKey}
              onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); sendKey('DpadRight', false); } }}
            >▶</button>
            <div></div>
            <button
              class="key-circle"
              onpointerdown={(e) => startRepeatKey('DpadDown', e)}
              onpointerup={stopHoldKey}
              onpointerleave={stopHoldKey}
              onpointercancel={stopHoldKey}
              onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); sendKey('DpadDown', false); } }}
            >▼</button>
            <div></div>
          </div>

          <div class="hint-caption">Hold arrows / Vol / Ch to repeat · Long-press OK / Home / Back / Power for menu</div>

          <div class="pill-row">
            <button
              class="btn-soft"
              onpointerdown={(e) => startLongPressKey('Back', 'Back', e)}
              onpointerup={() => endLongPressKey('Back')}
              onpointerleave={cancelLongPressKey}
              onpointercancel={cancelLongPressKey}
              onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); sendKey('Back', e.shiftKey); } }}
            >Back</button>
            <button
              class="btn-soft"
              onpointerdown={(e) => startLongPressKey('Home', 'Home', e)}
              onpointerup={() => endLongPressKey('Home')}
              onpointerleave={cancelLongPressKey}
              onpointercancel={cancelLongPressKey}
              onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); sendKey('Home', e.shiftKey); } }}
            >Home</button>
            <button
              class="btn-soft"
              onpointerdown={(e) => startLongPressKey('MediaPlayPause', 'Play/Pause', e)}
              onpointerup={() => endLongPressKey('MediaPlayPause')}
              onpointerleave={cancelLongPressKey}
              onpointercancel={cancelLongPressKey}
              onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); sendKey('MediaPlayPause', e.shiftKey); } }}
            >Play / Pause</button>
            <button
              class="btn-soft"
              onpointerdown={(e) => startLongPressKey('Menu', 'Menu', e)}
              onpointerup={() => endLongPressKey('Menu')}
              onpointerleave={cancelLongPressKey}
              onpointercancel={cancelLongPressKey}
              onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); sendKey('Menu', e.shiftKey); } }}
            >Menu</button>
            <button
              class="btn-soft"
              onclick={() => (activeTarget === 'tv' ? toggleTvVoiceSearch() : sendKey('Voice'))}
            >Voice</button>
            <button
              class="btn-soft"
              onpointerdown={(e) => startLongPressKey('Power', 'Power', e)}
              onpointerup={() => endLongPressKey('Power')}
              onpointerleave={cancelLongPressKey}
              onpointercancel={cancelLongPressKey}
              onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); sendKey('Power', e.shiftKey); } }}
            >Power</button>
            <button
              class="btn-soft"
              onpointerdown={(e) => startRepeatKey('VolumeDown', e)}
              onpointerup={stopHoldKey}
              onpointerleave={stopHoldKey}
              onpointercancel={stopHoldKey}
              onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); sendKey('VolumeDown', false); } }}
            >Vol −</button>
            <button
              class="btn-soft"
              onpointerdown={(e) => startRepeatKey('VolumeUp', e)}
              onpointerup={stopHoldKey}
              onpointerleave={stopHoldKey}
              onpointercancel={stopHoldKey}
              onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); sendKey('VolumeUp', false); } }}
            >Vol +</button>
            <button class="btn-soft" onclick={() => sendKey('VolumeMute')}>Mute</button>
            {#if activeTarget === 'tv'}
              <button
                class="btn-soft"
                onpointerdown={(e) => startRepeatKey('ChannelDown', e)}
                onpointerup={stopHoldKey}
                onpointerleave={stopHoldKey}
                onpointercancel={stopHoldKey}
                onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); sendKey('ChannelDown', false); } }}
              >Ch −</button>
              <button
                class="btn-soft"
                onpointerdown={(e) => startRepeatKey('ChannelUp', e)}
                onpointerup={stopHoldKey}
                onpointerleave={stopHoldKey}
                onpointercancel={stopHoldKey}
                onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); sendKey('ChannelUp', false); } }}
              >Ch +</button>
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
          {#if activeTarget === 'tv'}
            <div class="surface-card">
              <div class="card-top">
                <h3>TV Mouse · Use PC Mouse</h3>
                <span class="device-badge badge-indigo">
                  {tvMouseActive ? (tvMousePointerLocked ? 'Pointer Locked · Esc' : 'Live Capture · Esc') : 'Ctrl+Shift+M'}
                </span>
              </div>
              <div class="pill-row" style="align-items: center; margin-top: 6px;">
                {#if tvMouseActive}
                  <button class="btn-coral-sm" onclick={releaseTvMouse}>Stop (Esc)</button>
                {:else}
                  <button class="btn-primary-sm" onclick={() => engageTvMouse()}>Use PC Mouse</button>
                {/if}
                <button
                  class="btn-soft"
                  onclick={() => invoke('toggle_tv_mouse_overlay').catch(() => {})}
                  title="Global background shortcut: Ctrl+Shift+M"
                >
                  Overlay (Ctrl+Shift+M)
                </button>
                <button class="btn-soft" onclick={hideTvMouse}>Hide Cursor</button>
                <label class="file-meta" style="display:flex; align-items:center; gap:6px; margin-left:auto;">
                  <span>Speed {tvMouseSensitivity.toFixed(1)}×</span>
                  <input
                    class="tv-vol-slider"
                    style="width: 84px;"
                    type="range"
                    min="0.6"
                    max="3.5"
                    step="0.1"
                    bind:value={tvMouseSensitivity}
                  />
                </label>
              </div>
              <!-- svelte-ignore a11y_no_noninteractive_tabindex a11y_no_noninteractive_element_interactions -->
              <div
                bind:this={tvMousePadEl}
                class="uc-pad tv-mouse-pad"
                class:locked={tvMouseActive}
                tabindex="0"
                role="application"
                aria-label="PC Mouse to Android TV Cursor Pad"
                onmousemove={onTvMouseMove}
                onmousedown={onTvMouseDown}
                onmouseup={onTvMouseUp}
                onwheel={onTvMouseWheel}
                oncontextmenu={(e) => e.preventDefault()}
                onkeydown={onTvMouseKeyDown}
              >
                {#if tvMouseActive}
                  <strong>Driving Live TV Cursor</strong>
                  <span>Move PC Mouse = TV Cursor · Left = Click/Drag · Right = Back · Wheel = Scroll · Esc = Stop</span>
                {:else}
                  <strong>Click pad or "Use PC Mouse" to drive TV cursor</strong>
                  <span>Real OS pointer via /dev/uhid · Move, Left Click/Drag, Right Click (Back), Wheel Scroll</span>
                {/if}
              </div>
            </div>
          {/if}

          <div class="surface-card">
            <div class="card-top">
              <h3>Quick Apps</h3>
            </div>
            <div class="apps-wrap">
              {#each activeTarget === 'tv' ? tvApps : phoneApps as app}
                <button
                  class="app-chip"
                  onclick={() => launchApp(app.pkg, app.name)}
                ><span class="app-chip-dot" style={`background:${app.fg}`}></span>{app.name}</button>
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
        {#if (status?.paired_peers?.length ?? 0) > 0}
          <select class="media-select" aria-label="Target device for Continuity session" bind:value={selectedStudioPeerId}>
            <option value="">Auto (single connected device)</option>
            {#each status!.paired_peers as p}
              <option value={p.device_id}>
                {p.device_name} ({p.device_type}){isPeerConnected(p.device_id) ? ' · Online' : ''}
              </option>
            {/each}
          </select>
        {/if}
      </header>

      <div class="control-layout">
        <!-- PipeWire Virtual Audio Sink -->
        <div class="surface-card">
          <div class="card-top">
            <h3>PipeWire Audio Sink</h3>
            <span class="device-badge badge-indigo">
              {status?.audio_sink?.active
                ? `Live · 48kHz${status?.session_grants?.audio_device_id ? ` · ${peerLabel(status.session_grants.audio_device_id)}` : ''}`
                : 'Idle'}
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
              {status?.mic?.active
                ? `Live · ${status.mic.chunks_received} pkts`
                : status?.session_grants?.mic_device_id
                  ? `Granted · ${peerLabel(status.session_grants.mic_device_id)}`
                  : 'Idle'}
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
              {#if status?.session_grants?.camera_device_id}
                {peerLabel(status.session_grants.camera_device_id)} · {status?.camera?.v4l2_ready ? status.camera.v4l2_device : 'Preview'}
              {:else}
                {status?.camera?.v4l2_ready ? status.camera.v4l2_device : 'Preview only'}
              {/if}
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
                ? `Live · ${status.display_stream.fps} fps · ${status?.session_grants?.screen_device_id ? peerLabel(status.session_grants.screen_device_id) : (status.display_stream.backend ?? 'pipewire')}`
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
          <button class="btn-soft" disabled={browsingFile} onclick={browseFile}>
            {browsingFile ? 'Opening…' : 'Browse'}
          </button>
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
          <div class="card-top">
            <h3 style="margin: 0;">Encrypted Transfers ({status.active_transfers.length})</h3>
            {#if status.active_transfers.some((t) => !isTransferInFlight(t.state))}
              <button class="btn-soft" onclick={clearFinishedTransfers}>Clear finished</button>
            {/if}
          </div>
          <div class="files-list">
            {#each status.active_transfers as t}
              <div class="transfer-item">
                <div class="transfer-head">
                  <div>
                    <strong>{t.name}</strong>
                    <div class="file-meta">
                      {t.direction === 'download' ? 'PC → Phone' : 'Phone → PC'} · {formatBytes(t.bytes_transferred)} / {formatBytes(t.size)} · {t.state.toUpperCase()}
                    </div>
                  </div>
                  <div class="pill-row">
                    {#if isTransferInFlight(t.state)}
                      <button class="btn-revoke-pill" onclick={() => cancelTransfer(t.transfer_id)}>
                        Cancel
                      </button>
                    {:else if t.state.toLowerCase() === 'completed'}
                      {#if t.direction === 'download'}
                        <span class="file-meta">Sent ✓</span>
                      {:else}
                        <button class="btn-soft" onclick={openFolder}>Open</button>
                      {/if}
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
          <div>
            <h3>Wireless Phone Storage Browser</h3>
            {#if status?.session_grants?.storage_device_id}
              <div class="file-meta">Session granted to: {peerLabel(status.session_grants.storage_device_id)}</div>
            {/if}
          </div>
          <div class="pill-row">
            {#if (status?.paired_peers?.filter((p) => p.device_type === 'phone').length ?? 0) > 1}
              <select class="media-select" aria-label="Phone device for storage browser" bind:value={selectedStudioPeerId}>
                <option value="">Auto (connected Phone)</option>
                {#each status!.paired_peers.filter((p) => p.device_type === 'phone') as p}
                  <option value={p.device_id}>
                    {p.device_name}{isPeerConnected(p.device_id) ? ' · Online' : ''}
                  </option>
                {/each}
              </select>
            {/if}
            <button class="btn-soft" disabled={loadingStorage} onclick={() => browsePhoneFolder(storageFolder)}>
              {loadingStorage ? 'Loading...' : 'Refresh Phone'}
            </button>
          </div>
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

      <div class="surface-card" style="display: flex; flex-direction: column; gap: 14px;">
        <div style="display: flex; justify-content: space-between; align-items: center; gap: 16px; flex-wrap: wrap;">
          <div>
            <h3 style="margin: 0 0 4px;">Material 3 Expressive Appearance</h3>
            <div class="file-meta">
              Choose Light, Dark, or System mode and any of 10 synchronized seed palettes across PC, Phone, and Android TV.
            </div>
          </div>
          <div class="mode-seg" role="group" aria-label="Appearance mode">
            {#each ['system', 'light', 'dark'] as tm}
              <button
                class="mode-btn"
                class:active={themeConfig.mode === tm}
                onclick={() => setThemeMode(tm as ThemeMode)}
              >{tm.charAt(0).toUpperCase() + tm.slice(1)}</button>
            {/each}
          </div>
        </div>
        <div class="theme-preset-grid">
          {#each THEME_PRESETS as preset}
            <button
              class="theme-swatch-btn"
              class:selected={themeConfig.presetId === preset.id || themeConfig.seed === preset.seed}
              onclick={() => selectThemePreset(preset)}
              aria-label={`Select ${preset.name} palette`}
            >
              <span class="swatch-dot" style={`background: ${preset.hex}; border-color: ${preset.lightPreview};`}></span>
              <span class="swatch-name">{preset.name}</span>
            </button>
          {/each}
        </div>
      </div>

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

      <div class="surface-card">
        <div class="card-top">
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
          <div class="pill-row">
            <button
              class="btn-soft"
              onclick={() => (circlePanelMode = circlePanelMode === 'backup' ? 'none' : 'backup')}
            >Backup Root</button>
            <button
              class="btn-soft"
              onclick={() => (circlePanelMode = circlePanelMode === 'restore' ? 'none' : 'restore')}
            >Restore Root</button>
            <button class="btn-primary-sm" onclick={syncTrustCircle}>Sync Circle Now</button>
          </div>
        </div>

        {#if status?.trust_circle?.members && status.trust_circle.members.length > 0}
          <div class="pill-row" style="margin-top: 10px;">
            {#each status.trust_circle.members as member}
              <span class="device-badge badge-indigo">
                {member.device_name} · {member.device_type} · #{member.serial}
              </span>
            {/each}
          </div>
        {/if}

        {#if circlePanelMode === 'backup'}
          <div style="margin-top: 12px; display: flex; flex-direction: column; gap: 8px;">
            <div class="text-send-row">
              <input
                type="password"
                bind:value={circleBackupPassphrase}
                placeholder="Backup passphrase (min 8 characters)..."
              />
              <button class="btn-primary-sm" onclick={exportCircleBackup}>Export Encrypted Backup</button>
            </div>
            {#if circleBackupResult}
              <div class="file-meta">
                Saved encrypted root (PBKDF2 + ChaCha20-Poly1305, <code>0600</code>): <code>{circleBackupResult.path}</code>
              </div>
              <div class="pill-row">
                <button class="btn-teal-sm" onclick={copyCircleBundle}>Copy Encrypted Bundle</button>
                <button class="btn-soft" onclick={() => openDownloadedPath(circleBackupResult!.path)}>Reveal File</button>
              </div>
            {/if}
          </div>
        {:else if circlePanelMode === 'restore'}
          <div style="margin-top: 12px; display: flex; flex-direction: column; gap: 8px;">
            <textarea
              rows="4"
              style="width: 100%; font-family: monospace; font-size: 12px; border-radius: 12px; padding: 10px; border: 1px solid var(--md-sys-color-outline-variant); background: var(--m3-surface-soft); color: var(--m3-ink);"
              bind:value={circleRestoreJson}
              placeholder="Paste encrypted Trust Circle backup JSON..."
            ></textarea>
            <div class="text-send-row">
              <input
                type="password"
                bind:value={circleRestorePassphrase}
                placeholder="Backup passphrase..."
              />
              <button class="btn-coral-sm" onclick={restoreCircleBackup}>Restore Root & Sync</button>
            </div>
          </div>
        {/if}
      </div>

      <!-- Time-Limited Guest Browser Remote -->
      <div class="surface-card">
        <div class="card-top">
          <div>
            <h3 style="margin: 0 0 4px;">{msg('guest.title')}</h3>
            <div class="file-meta">
              {#if status?.guest_remote?.active}
                {status.guest_remote.approved
                  ? `Approved (${status.guest_remote.client_ip}) · ${status.guest_remote.events_count} input events · ${formatCountdown(status.guest_remote.remaining_secs)} left`
                  : status.guest_remote.pending_approval
                    ? `Waiting for approval: ${status.guest_remote.guest_name} (${status.guest_remote.pending_ip})`
                    : `QR active · Expires in ${formatCountdown(status.guest_remote.remaining_secs)} · Input-only`}
              {:else}
                Generate a 15-minute browser touchpad link for a friend (requires your approval, zero file/clipboard access).
              {/if}
            </div>
          </div>
          <div class="pill-row">
            {#if status?.guest_remote?.active}
              <button class="btn-coral-sm" onclick={revokeGuestRemote}>{msg('guest.revoke')}</button>
            {:else}
              <button class="btn-teal-sm" onclick={startGuestRemote}>{msg('guest.start')}</button>
            {/if}
          </div>
        </div>
        {#if status?.guest_remote?.active}
          <div class="wizard-pair-box" style="margin-top: 12px;">
            <div style="min-width: 0; flex: 1;">
              <code>{status.guest_remote.url}</code>
              {#if status.guest_remote.pending_approval}
                <div class="pill-row" style="margin-top: 10px;">
                  <button class="btn-coral-solid" onclick={() => approveGuestRemote(true)}>{msg('guest.approve')}</button>
                  <button class="btn-coral-white" onclick={() => approveGuestRemote(false)}>{msg('guest.deny')}</button>
                </div>
              {/if}
            </div>
            {#if guestQrDataUrl}
              <div class="qr-pill">
                <img src={guestQrDataUrl} alt="Guest Web Remote QR" width="120" height="120" />
              </div>
            {/if}
          </div>
        {/if}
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
                    {@render permissionPresetRow(peer)}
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

  {#if showWizard}
    <div class="drop-modal-backdrop" role="dialog" aria-modal="true" aria-label="Ecosystem 60-Second Setup Wizard">
      <div class="drop-modal wizard-modal">
        <div class="card-top">
          <div class="eyebrow">60-SECOND SETUP WIZARD · STEP {wizardStep} OF 3</div>
          <button class="btn-soft" onclick={() => closeWizard(true)}>Skip</button>
        </div>

        {#if wizardStep === 1}
          <h2 style="margin-top: 6px;">Link your Phone or Android TV</h2>
          <p class="muted-copy">
            Scan this QR code with Ecosystem on your Phone, or open Ecosystem on your Android TV and enter the 6-digit PIN.
          </p>
          <div class="wizard-pair-box">
            <div>
              <div class="coral-eyebrow">6-DIGIT PIN · {formatCountdown(status?.pairing_remaining_secs ?? 120)}</div>
              <div class="code-giant">{status?.pairing_pin || '------'}</div>
              <div class="file-meta">{status?.ip}:{status?.ws_port} · FP {formatFp(status?.fingerprint)}</div>
            </div>
            {#if qrDataUrl}
              <div class="qr-pill">
                <img src={qrDataUrl} alt="Setup QR" width="144" height="144" />
              </div>
            {/if}
          </div>
          <div class="pill-row" style="margin-top: 14px;">
            <button class="btn-soft" onclick={copyPairingUri}>{copiedUri ? 'Copied!' : 'Copy Pair Link'}</button>
            <button class="btn-soft" onclick={rotatePin}>New PIN</button>
            {#if (status?.paired_peers?.length ?? 0) > 0}
              <button class="btn-primary-sm" onclick={() => (wizardStep = 3)}>Choose Preset →</button>
            {/if}
          </div>
        {:else if wizardStep === 2}
          {@const req = status?.pending_pairs?.[0]}
          {#if req}
            <h2 style="margin-top: 6px;">Confirm {req.device_name}</h2>
            <p class="muted-copy">Make sure the 6-digit Short Auth Code on your screen matches your device:</p>
            <div class="code-giant" style="margin: 12px 0;">{formatAuthCode(req.auth_code)}</div>
            <div class="file-meta">FP {formatFp(req.fingerprint)}</div>
            <div class="pill-row" style="margin-top: 16px;">
              <button
                class="btn-coral-sm"
                onclick={async () => {
                  await resolvePendingPair(req, true);
                  wizardPeerId = req.device_id;
                  wizardStep = 3;
                }}
              >Approve & Continue</button>
              <button
                class="btn-soft"
                onclick={async () => {
                  await resolvePendingPair(req, false);
                  wizardStep = 1;
                }}
              >Deny</button>
            </div>
          {:else}
            <p class="muted-copy">Waiting for device confirmation…</p>
            <button class="btn-primary-sm" onclick={() => (wizardStep = 3)}>Continue to Presets</button>
          {/if}
        {:else}
          <h2 style="margin-top: 6px;">Pick an access preset</h2>
          <p class="muted-copy">
            Choose what this device is allowed to do. You can adjust any capability later in Advanced Mode.
          </p>
          <div class="wizard-presets">
            <button class="preset-card" onclick={() => wizardSelectPreset('remote')}>
              <strong>Remote only</strong>
              <span>Touchpad, keyboard & TV remote keys only. Clipboard, files & camera stay off.</span>
            </button>
            <button class="preset-card recommended" onclick={() => wizardSelectPreset('everyday')}>
              <strong>Everyday (Recommended)</strong>
              <span>Clipboard sync, notifications, Ask-first file drops & remote control.</span>
            </button>
            <button class="preset-card" onclick={() => wizardSelectPreset('everything')}>
              <strong>Everything</strong>
              <span>All Continuity powers: Phone Webcam, Virtual Mic, Sidecar Display, Storage & Quick Actions.</span>
            </button>
          </div>
        {/if}
      </div>
    </div>
  {/if}

  {#if showPalette}
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
    <div
      class="drop-modal-backdrop"
      role="dialog"
      aria-modal="true"
      aria-label="Command Palette"
      tabindex="-1"
      onclick={(e) => { if (e.target === e.currentTarget) showPalette = false; }}
      onkeydown={(e) => {
        if (e.key === 'ArrowDown') {
          e.preventDefault();
          paletteIdx = Math.min(Math.max(0, filteredPalette.length - 1), paletteIdx + 1);
        } else if (e.key === 'ArrowUp') {
          e.preventDefault();
          paletteIdx = Math.max(0, paletteIdx - 1);
        } else if (e.key === 'Enter') {
          e.preventDefault();
          executePaletteItem();
        }
      }}
    >
      <div class="drop-modal palette-modal">
        <div class="palette-head">
          <input
            bind:this={paletteInputEl}
            type="text"
            bind:value={paletteQuery}
            oninput={() => (paletteIdx = 0)}
            placeholder="Type a command: ring phone, send file, cast clipboard link, doctor..."
            aria-label="Search commands"
          />
          <button class="btn-soft" onclick={() => (showPalette = false)}>Esc</button>
        </div>
        <div class="palette-list">
          {#if filteredPalette.length === 0}
            <div class="muted-copy" style="padding: 12px;">No matching commands.</div>
          {:else}
            {#each filteredPalette as cmd, i}
              <button
                class="palette-item"
                class:selected={i === paletteIdx}
                onmouseenter={() => (paletteIdx = i)}
                onclick={() => executePaletteItem(cmd)}
              >
                <div>
                  <strong>{cmd.title}</strong>
                  <div class="file-meta">{cmd.subtitle}</div>
                </div>
                {#if cmd.badge}
                  <span class="device-badge badge-indigo">{cmd.badge}</span>
                {/if}
              </button>
            {/each}
          {/if}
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
    color: var(--md-sys-color-on-tertiary);
    font-size: 11px;
    font-weight: 800;
    display: grid;
    place-items: center;
  }

  .rail-item:hover .rail-pill {
    background: color-mix(in srgb, var(--m3-primary) 12%, transparent);
  }

  .rail-item.active .rail-pill {
    background: var(--m3-primary);
    color: var(--md-sys-color-on-primary);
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
    color: var(--md-sys-color-on-primary);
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
    box-shadow: 0 0 0 4px color-mix(in srgb, var(--m3-primary) 35%, transparent);
  }

  .card-indigo {
    background: var(--m3-primary);
    color: var(--md-sys-color-on-primary);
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
    color: color-mix(in srgb, var(--md-sys-color-on-primary) 82%, transparent);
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
  .badge-white-coral { background: color-mix(in srgb, var(--m3-surface) 90%, transparent); color: var(--m3-ink); }
  .badge-white-teal { background: color-mix(in srgb, var(--m3-surface) 90%, transparent); color: var(--m3-ink); }

  .hub-bottom {
    display: grid;
    grid-template-columns: 1.1fr 1fr;
    gap: 20px;
    flex: 1;
  }

  .surface-card {
    background: var(--m3-surface);
    border: 1px solid var(--m3-card-border);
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
    background: var(--m3-surface);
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
    background: var(--md-sys-color-on-primary);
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
    color: var(--md-sys-color-on-tertiary);
    font-size: 16px;
    font-weight: 800;
    cursor: pointer;
  }

  .btn-coral-white {
    flex: 1;
    height: 54px;
    border: 0;
    border-radius: 27px;
    background: color-mix(in srgb, var(--m3-surface) 90%, transparent);
    color: var(--m3-ink);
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
    background: var(--m3-surface);
    color: var(--m3-ink);
    font-size: 15px;
    font-weight: 800;
    cursor: pointer;
  }

  .seg-left { border-radius: 24px 10px 10px 24px; }
  .seg-right { border-radius: 10px 24px 24px 10px; }

  .seg-active {
    background: var(--m3-primary);
    color: var(--md-sys-color-on-primary);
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
    color: var(--md-sys-color-on-primary);
    font-size: 16px;
    font-weight: 900;
    cursor: pointer;
    user-select: none;
  }

  .key-circle:active,
  .key-ok:active {
    transform: scale(0.95);
  }

  .hint-caption {
    text-align: center;
    font-size: 12px;
    font-weight: 600;
    color: var(--m3-ink-muted);
    margin: -2px 0 12px;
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
    color: var(--md-sys-color-on-primary);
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
    color: var(--md-sys-color-on-tertiary);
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
    color: var(--md-sys-color-on-secondary);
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
    padding: 0 14px;
    border: 1px solid var(--m3-card-border);
    border-radius: 20px;
    background: var(--m3-surface-soft);
    color: var(--m3-ink);
    font-size: 14px;
    font-weight: 800;
    display: inline-flex;
    align-items: center;
    gap: 8px;
    cursor: pointer;
  }

  .app-chip-dot {
    width: 8px;
    height: 8px;
    border-radius: 999px;
    flex: none;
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
    background: var(--m3-surface);
    color: var(--m3-ink-muted);
    font-size: 13px;
    font-weight: 800;
    cursor: pointer;
  }

  .perm-pill.on {
    border-color: var(--m3-primary);
    background: var(--m3-primary);
    color: var(--md-sys-color-on-primary);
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
    color: var(--md-sys-color-on-primary);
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
    background: var(--m3-surface);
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
    background: color-mix(in srgb, var(--m3-primary) 18%, transparent);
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

  .tv-media-card {
    padding: 18px 24px;
    border-radius: 30px;
    margin-bottom: 16px;
  }

  .tv-media-head {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 14px;
    flex-wrap: wrap;
  }

  .tv-status-pill {
    display: inline-block;
    padding: 2px 8px;
    border-radius: 999px;
    background: var(--m3-surface-soft);
    color: var(--m3-ink);
    font-size: 11px;
    font-weight: 800;
    margin-inline-end: 6px;
  }

  .tv-status-pill.playing {
    background: color-mix(in srgb, var(--m3-primary) 18%, transparent);
    color: var(--m3-primary);
  }

  .tv-vol-row {
    display: flex;
    align-items: center;
    gap: 12px;
    margin-top: 12px;
  }

  .tv-vol-slider {
    flex: 1;
    accent-color: var(--m3-primary);
    cursor: pointer;
  }

  .tv-vol-pct {
    min-width: 42px;
    text-align: end;
    font-size: 13px;
    font-weight: 800;
    color: var(--m3-ink);
  }

  .tv-voice-card {
    padding: 16px 22px;
    border-radius: 28px;
    margin-bottom: 14px;
    border: 1.5px solid transparent;
  }

  .tv-voice-card.listening {
    border-color: var(--m3-primary);
  }

  .tv-voice-controls {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px;
    margin-top: 12px;
  }

  .active-chip {
    background: color-mix(in srgb, var(--m3-primary) 18%, transparent);
    color: var(--m3-primary);
  }

  .tv-voice-meters {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(180px, 1fr));
    gap: 10px;
    margin-top: 10px;
  }

  .meter-row {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 12px;
    font-weight: 700;
  }

  .meter-track {
    flex: 1;
    height: 8px;
    border-radius: 999px;
    background: var(--m3-surface-soft);
    overflow: hidden;
  }

  .meter-fill {
    height: 100%;
    background: var(--m3-primary);
    transition: width 100ms ease-out;
  }

  .meter-fill.rec {
    background: #d92d20;
  }

  .pc-mic-banner {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
    padding: 10px 16px;
    border-radius: 18px;
    background: var(--md-sys-color-error-container);
    border: 1.5px solid var(--md-sys-color-error);
    color: var(--md-sys-color-on-error-container);
    margin-bottom: 14px;
  }

  .pc-mic-banner-left {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
    font-size: 13px;
  }

  .rec-dot {
    width: 10px;
    height: 10px;
    border-radius: 999px;
    background: var(--md-sys-color-error);
    box-shadow: 0 0 0 4px color-mix(in srgb, var(--md-sys-color-error) 22%, transparent);
    flex-shrink: 0;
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
    background: color-mix(in srgb, var(--m3-primary) 12%, transparent);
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
    background: var(--m3-coral);
    border: 3px solid var(--m3-surface);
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
    background: color-mix(in srgb, var(--m3-surface) 88%, transparent);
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
    background: color-mix(in srgb, var(--m3-surface) 88%, transparent);
    color: var(--m3-ink);
    cursor: pointer;
  }

  .qa-chip:hover {
    background: var(--m3-surface);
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
    background: var(--m3-surface);
    color: var(--m3-ink);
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
    background: var(--md-sys-color-inverse-surface);
    color: var(--md-sys-color-inverse-on-surface);
    padding: 12px 24px;
    border-radius: 28px;
    font-weight: 800;
    font-size: 14px;
    box-shadow: 0 12px 32px rgba(27, 27, 36, 0.28);
    z-index: 50;
  }

  .rail-spacer {
    flex: 1;
  }

  .simple-actions-grid {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 16px;
  }

  .hero-action {
    border-radius: 36px;
    padding: 24px;
    display: flex;
    flex-direction: column;
    gap: 8px;
    cursor: pointer;
    user-select: none;
    transition: transform 180ms var(--m3-spring), box-shadow 180ms var(--m3-ease);
  }

  .hero-action:hover {
    transform: translateY(-2px);
    box-shadow: 0 10px 24px rgba(27, 27, 36, 0.08);
  }

  .action-send {
    background: var(--m3-primary);
    color: var(--md-sys-color-on-primary);
  }

  .action-send .hero-action-eyebrow,
  .action-send .hero-action-sub {
    color: color-mix(in srgb, var(--md-sys-color-on-primary) 82%, transparent);
  }

  .action-control {
    background: var(--m3-coral-container);
    color: var(--m3-on-coral-container);
  }

  .action-control .hero-action-eyebrow,
  .action-control .hero-action-sub {
    color: var(--m3-coral-muted);
  }

  .action-cast {
    background: var(--m3-teal-container);
    color: var(--m3-on-teal-container);
  }

  .action-cast .hero-action-eyebrow,
  .action-cast .hero-action-sub {
    color: var(--m3-teal-muted);
  }

  .action-find {
    background: var(--m3-surface);
    color: var(--m3-ink);
  }

  .action-find .hero-action-eyebrow {
    color: var(--m3-coral);
  }

  .action-find .hero-action-sub {
    color: var(--m3-ink-muted);
  }

  .hero-action-eyebrow {
    font-size: 11px;
    font-weight: 800;
    letter-spacing: 0.08em;
  }

  .hero-action-title {
    font-size: 30px;
    font-weight: 900;
    letter-spacing: -0.02em;
    line-height: 1.05;
  }

  .hero-action-sub {
    font-size: 13px;
    font-weight: 600;
    line-height: 1.35;
    margin-bottom: 4px;
  }

  .preset-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    margin: 6px 0 8px;
  }

  .preset-label {
    font-size: 12px;
    font-weight: 800;
    color: var(--m3-ink-muted);
  }

  .preset-chip {
    height: 28px;
    padding: 0 12px;
    border: 0;
    border-radius: 14px;
    background: var(--m3-primary-container);
    color: var(--m3-on-primary-container);
    font-size: 12px;
    font-weight: 800;
    cursor: pointer;
  }

  .preset-chip:hover {
    background: var(--m3-primary);
    color: var(--md-sys-color-on-primary);
  }

  .clip-row {
    background: var(--m3-surface-soft);
    border-radius: 22px;
    padding: 12px 16px;
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }

  .clip-row.pinned {
    background: var(--m3-primary-soft);
  }

  .clip-preview {
    font-weight: 700;
    font-size: 14px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .wizard-modal {
    max-width: 680px;
    border: 0;
  }

  .wizard-pair-box {
    margin-top: 14px;
    padding: 18px 22px;
    border-radius: 28px;
    background: var(--m3-coral-container);
    color: var(--m3-on-coral-container);
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 16px;
    flex-wrap: wrap;
  }

  .wizard-presets {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(180px, 1fr));
    gap: 12px;
    margin-top: 14px;
  }

  .preset-card {
    border: 2px solid var(--m3-primary-soft);
    background: var(--m3-surface-soft);
    color: var(--m3-ink);
    border-radius: 26px;
    padding: 18px;
    text-align: left;
    display: flex;
    flex-direction: column;
    gap: 6px;
    cursor: pointer;
  }

  .preset-card strong {
    font-size: 16px;
    font-weight: 900;
  }

  .preset-card span {
    font-size: 13px;
    font-weight: 600;
    color: var(--m3-ink-muted);
    line-height: 1.35;
  }

  .preset-card.recommended {
    background: var(--m3-primary-container);
    border-color: var(--m3-primary);
    color: var(--m3-on-primary-container);
  }

  .palette-modal {
    max-width: 620px;
    border: 0;
    padding: 20px 22px;
  }

  .palette-head {
    display: flex;
    gap: 10px;
    align-items: center;
  }

  .palette-list {
    margin-top: 12px;
    max-height: 360px;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .palette-item {
    border: 0;
    border-radius: 20px;
    padding: 12px 16px;
    background: var(--m3-surface-soft);
    color: var(--m3-ink);
    text-align: left;
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
    cursor: pointer;
  }

  .palette-item.selected {
    background: var(--m3-primary-container);
    color: var(--m3-on-primary-container);
  }

  :global([dir='rtl']) .workspace {
    padding: 32px 8px 32px 36px;
  }

  :global([dir='rtl']) .device-card,
  :global([dir='rtl']) .preset-card,
  :global([dir='rtl']) .palette-item {
    text-align: right;
  }

  :global([dir='rtl']) .m3-thumb {
    left: auto;
    right: 6px;
  }

  :global([dir='rtl']) .m3-switch.on .m3-thumb {
    left: auto;
    right: 30px;
  }

  .theme-preset-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(175px, 1fr));
    gap: 10px;
  }

  .theme-swatch-btn {
    border: 2px solid var(--md-sys-color-outline-variant, transparent);
    border-radius: 20px;
    padding: 10px 12px;
    background: var(--m3-surface-soft);
    color: var(--m3-ink);
    display: flex;
    align-items: center;
    gap: 10px;
    cursor: pointer;
    font-size: 13px;
    font-weight: 700;
    text-align: left;
  }

  .theme-swatch-btn.selected {
    background: var(--m3-primary-container);
    color: var(--m3-on-primary-container);
    border-color: var(--m3-primary);
  }

  .swatch-dot {
    width: 22px;
    height: 22px;
    border-radius: 999px;
    border: 2px solid;
    flex: none;
  }

  .swatch-name {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
</style>
