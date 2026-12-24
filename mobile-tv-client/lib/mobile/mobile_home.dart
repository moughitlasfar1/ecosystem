import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import '../core/clipboard_bridge.dart';
import '../core/discovery_service.dart';
import '../core/l10n.dart';
import '../core/pairing_service.dart';
import '../core/protocol.dart';
import '../core/secure_channel.dart';
import '../core/theme_manager.dart';
import '../core/transfer_service.dart';
import '../core/ui_tokens.dart';
import '../core/ws_client.dart';
import 'desk_companion_screen.dart';
import 'files_screen.dart';
import 'remote_screen.dart';
import 'sidecar_screen.dart';
import 'touchpad_screen.dart';
import 'widgets/one_handed_home_sheet.dart';

/// Material 3 Expressive Phone shell powered by ThemeManager & Dynamic Color.
class MobileHomeScreen extends StatefulWidget {
  final PlatformBridge platformBridge;
  final VoidCallback onSwitchToTv;
  final EcosystemL10n l10n;
  final ValueChanged<AppLocale>? onChangeLocale;
  final ThemeManager? themeManager;

  const MobileHomeScreen({
    super.key,
    required this.platformBridge,
    required this.onSwitchToTv,
    this.l10n = const EcosystemL10n(AppLocale.en),
    this.onChangeLocale,
    this.themeManager,
  });

  @override
  State<MobileHomeScreen> createState() => _MobileHomeScreenState();
}

class _MobileHomeScreenState extends State<MobileHomeScreen>
    with WidgetsBindingObserver {
  final DiscoveryService _discovery = DiscoveryService();
  final PairingService _pairing = PairingService();
  final EcosystemWsClient _pcWs = EcosystemWsClient();
  final EcosystemWsClient _tvWs = EcosystemWsClient();

  String _deviceId = 'phone-init';
  String _publicKey = '';
  String _privateSeed = '';
  int _tabIndex = 0; // 0 = PC Touchpad, 1 = TV Remote, 2 = Files
  bool _homeSheetMode = true; // Minimal 3-zone one-handed bottom sheet on Home
  String _activeTarget = 'pc'; // 'pc' | 'phone' | 'tv'
  final InMemoryClipboardRingBuffer _recentClipboard =
      InMemoryClipboardRingBuffer(maxItems: 3);
  bool _keyboardBarOpen = false;
  List<DiscoveredPeer> _peers = [];
  Set<String> _trustedIds = {};
  Set<String> _trustedFingerprints = {};

  DiscoveredPeer? _pcPeer;
  DiscoveredPeer? _tvPeer;
  bool _pcConnected = false;
  bool _tvConnected = false;
  bool _pcAuthenticated = false;
  bool _tvAuthenticated = false;
  List<String> _pcCaps = List.of(kDefaultClientCaps);
  List<String> _tvCaps = List.of(kDefaultClientCaps);
  TransferService? _transferService;
  String? _pendingPcPin;
  String? _pendingTvPin;
  bool _notifAccessEnabled = false;
  bool _cameraStreaming = false;
  bool _micStreaming = false;
  bool _audioReceiving = false;
  bool _findRinging = false;
  String _findMessage = '';
  bool _ucCursorActive = false;
  double _ucCursorX = 0.5;
  double _ucCursorY = 0.5;
  Map<String, dynamic>? _pcMedia;
  Map<String, dynamic>? _tvMedia;
  bool _touchpadNowPlayingAtBottom = false;
  bool _touchpadNowPlayingCollapsed = false;
  double _touchpadNowPlayingDragOffset = 0.0;
  String? _voiceSessionId;
  double _voicePeakDb = -90.0;
  String _voiceStatus = 'idle';
  String _voicePartial = '';
  int _openVoiceSeq = 0;
  bool _trustedWifiOnly = false;
  List<String> _trustedSsids = const [];
  String _currentSsid = '';
  bool _networkAllowed = true;
  bool _universalControlOptIn = false;
  bool _accessibilityEnabled = false;
  bool _phoneStateGranted = false;
  bool _nativePcConnected = false;
  bool _nativeTvConnected = false;
  DateTime? _pausedAt;
  List<DeskAppItem> _deskApps = const [];
  bool _deskRecording = false;
  final StreamController<List<DeskAppItem>> _deskAppsCtrl =
      StreamController<List<DeskAppItem>>.broadcast();
  final StreamController<Map<String, dynamic>> _deskCaptureCtrl =
      StreamController<Map<String, dynamic>>.broadcast();

  StreamSubscription? _peersSub;
  StreamSubscription? _pcConnSub;
  StreamSubscription? _tvConnSub;
  StreamSubscription? _pcInSub;
  StreamSubscription? _tvInSub;
  StreamSubscription? _sharedFilesSub;
  StreamSubscription? _sharedTextSub;
  StreamSubscription? _launchActionSub;
  StreamSubscription? _voiceEventSub;
  StreamSubscription? _themeSyncSub;
  StreamSubscription? _nativeControlSub;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _bootstrap();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.paused ||
        state == AppLifecycleState.inactive) {
      _pausedAt ??= DateTime.now();
    } else if (state == AppLifecycleState.resumed) {
      final pausedDuration = _pausedAt != null
          ? DateTime.now().difference(_pausedAt!)
          : Duration.zero;
      _pausedAt = null;
      _refreshPermissionsAndReconnect(pausedDuration: pausedDuration);
    }
  }

  Future<void> _syncNativePeerStatus() async {
    final status = await widget.platformBridge.getNativePeerStatus();
    if (!mounted) return;
    setState(() {
      _nativePcConnected = status['pc'] == true;
      _nativeTvConnected = status['tv'] == true;
    });
  }

  void _forceReconnectTarget(String target) {
    unawaited(widget.platformBridge.ensureNativePeersConnected());
    if (target == 'pc') {
      if (_pcPeer != null) {
        if (_pcWs.currentUri != null) {
          _pcWs.forceReconnect();
        } else {
          _pcWs.connect(_pcPeer!.wsUri);
        }
      }
    } else {
      if (_tvPeer != null) {
        if (_tvWs.currentUri != null) {
          _tvWs.forceReconnect();
        } else {
          _tvWs.connect(_tvPeer!.wsUri);
        }
      }
      if (_pcPeer != null && (!_pcWs.isConnected || !_pcAuthenticated)) {
        if (_pcWs.currentUri != null) {
          _pcWs.forceReconnect();
        } else {
          _pcWs.connect(_pcPeer!.wsUri);
        }
      }
    }
    Future<void>.delayed(const Duration(milliseconds: 500), _syncNativePeerStatus);
  }

  Future<bool> _sendRemoteMessage(
    EcosystemMessage msg, {
    required String target,
  }) async {
    final EcosystemWsClient? primaryWs = target == 'pc'
        ? (_pcAuthenticated ? _pcWs : null)
        : (_tvAuthenticated ? _tvWs : (_pcAuthenticated ? _pcWs : null));
    if (primaryWs != null && primaryWs.send(msg)) {
      return true;
    }
    final ok = await widget.platformBridge.sendNativeRemoteMessage(
      target,
      msg.toJson(),
    );
    // Keep UI socket fresh in background whenever direct Flutter WS wasn't ready.
    _forceReconnectTarget(target);
    return ok;
  }

  Future<void> _refreshPermissionsAndReconnect({
    Duration pausedDuration = Duration.zero,
  }) async {
    final enabled = await widget.platformBridge.isNotificationAccessEnabled();
    final ucOptIn = await widget.platformBridge.getUniversalControlEnabled();
    var accEnabled = await widget.platformBridge.isAccessibilityEnabled();
    if (!ucOptIn && accEnabled) {
      await widget.platformBridge.disableAccessibilityService();
      accEnabled = false;
    }
    final phoneStateOk =
        await widget.platformBridge.isPhoneStatePermissionGranted();
    if (mounted) {
      setState(() {
        _notifAccessEnabled = enabled;
        _universalControlOptIn = ucOptIn;
        _accessibilityEnabled = accEnabled;
        _phoneStateGranted = phoneStateOk;
      });
    }
    await widget.platformBridge.ensureNativePeersConnected();
    await _syncNativePeerStatus();
    final staleResume = pausedDuration > const Duration(seconds: 25);
    if (_pcPeer != null &&
        (!_pcWs.isConnected || !_pcAuthenticated || staleResume)) {
      if (_pcWs.currentUri != null) {
        _pcWs.forceReconnect();
      } else {
        _pcWs.connect(_pcPeer!.wsUri);
      }
    }
    if (_tvPeer != null &&
        (!_tvWs.isConnected || !_tvAuthenticated || staleResume)) {
      if (_tvWs.currentUri != null) {
        _tvWs.forceReconnect();
      } else {
        _tvWs.connect(_tvPeer!.wsUri);
      }
    }
  }

  bool _isPeerRecognized(DiscoveredPeer peer) {
    if (_trustedIds.contains(peer.deviceId)) return true;
    if (peer.fingerprint.isNotEmpty &&
        peer.fingerprint != 'manual' &&
        peer.fingerprint != 'saved' &&
        _trustedFingerprints.contains(peer.fingerprint)) {
      return true;
    }
    return false;
  }

  Future<void> _refreshAutomationSettings() async {
    final cfg = await widget.platformBridge.getAutomationSettings();
    if (cfg != null && mounted) {
      setState(() {
        _trustedWifiOnly = cfg['trustedWifiOnly'] == true;
        _trustedSsids =
            (cfg['trustedSsids'] as List?)?.cast<String>() ?? const [];
        _currentSsid = (cfg['currentSsid'] as String?) ?? '';
        _networkAllowed = cfg['networkAllowed'] != false;
      });
    }
  }

  void _selectTab(int idx) {
    final clamped = idx.clamp(0, 2);
    setState(() {
      _tabIndex = clamped;
      if (clamped != 0) _keyboardBarOpen = false;
    });
    unawaited(widget.platformBridge.setLastActiveTab(clamped));
    unawaited(
      widget.platformBridge.setActiveRemoteTarget(clamped == 1 ? 'tv' : 'pc'),
    );
  }

  Future<void> _activateScene(String scene) async {
    await HapticFeedback.selectionClick();
    if (scene == 'home') {
      _selectTab(0);
      if (_pcPeer != null && !_pcWs.isConnected) {
        await _connectPeer(_pcPeer!);
      }
      _showToast(widget.l10n.t('scene.home_toast'));
    } else {
      _selectTab(1);
      if (_tvPeer != null && !_tvWs.isConnected) {
        await _connectPeer(_tvPeer!);
      }
      _showToast(widget.l10n.t('scene.movie_toast'));
    }
  }

  Future<void> _applyTrustCirclePayload(Map<String, dynamic> syncMap) async {
    final revokedList = await widget.platformBridge.applyTrustCircleSync(syncMap);
    if (revokedList == null) return;
    final revokedSet = revokedList.toSet();
    for (final revId in revokedSet) {
      await _pairing.revokeTrustedPeer(revId);
      if (_pcPeer?.deviceId == revId) {
        _pcWs.disconnect();
      }
      if (_tvPeer?.deviceId == revId) {
        _tvWs.disconnect();
      }
    }
    final certs = (syncMap['certificates'] as List?) ?? const [];
    for (final raw in certs) {
      if (raw is Map) {
        final devId = raw['device_id']?.toString() ?? '';
        final devPub = raw['device_pubkey']?.toString() ?? '';
        if (devId.isNotEmpty &&
            devPub.isNotEmpty &&
            devId != _deviceId &&
            !revokedSet.contains(devId)) {
          await _pairing.saveTrustedPeer(devId, devPub);
          await widget.platformBridge.savePinnedServerKey(devId, devPub);
        }
      }
    }
    await _reloadTrustCache();
  }

  Future<void> _reloadTrustCache() async {
    final ids = await _pairing.listTrustedDeviceIds();
    final fps = await _pairing.listTrustedFingerprints();
    if (mounted) {
      setState(() {
        _trustedIds = ids;
        _trustedFingerprints = fps;
      });
    }
  }

  Future<void> _bootstrap() async {
    _deviceId = await _pairing.getOrCreateDeviceId('phone');
    _publicKey = await _pairing.getOrCreatePublicKeyBase64();
    _privateSeed = await _pairing.getOrCreatePrivateSeedBase64();
    _transferService = TransferService(deviceId: _deviceId, pairing: _pairing);
    final savedTab = await widget.platformBridge.getLastActiveTab();
    final clampedTab = savedTab.clamp(0, 2);
    if (mounted) {
      setState(() => _tabIndex = clampedTab);
    }
    await widget.platformBridge
        .setActiveRemoteTarget(clampedTab == 1 ? 'tv' : 'pc');
    await _refreshAutomationSettings();
    await _reloadTrustCache();
    await widget.platformBridge.startClipboardService(
      deviceId: _deviceId,
      privateSeedB64: _privateSeed,
    );
    _notifAccessEnabled =
        await widget.platformBridge.isNotificationAccessEnabled();
    _universalControlOptIn =
        await widget.platformBridge.getUniversalControlEnabled();
    _accessibilityEnabled =
        await widget.platformBridge.isAccessibilityEnabled();
    if (!_universalControlOptIn && _accessibilityEnabled) {
      await widget.platformBridge.disableAccessibilityService();
      _accessibilityEnabled = false;
    }
    _phoneStateGranted =
        await widget.platformBridge.isPhoneStatePermissionGranted();

    _peersSub = _discovery.peersStream.listen(_onPeersDiscovered);
    _sharedFilesSub = widget.platformBridge.sharedFilesStream.listen(_onSharedFilesReceived);
    _sharedTextSub = widget.platformBridge.sharedTextStream.listen(_onSharedTextReceived);
    _launchActionSub = widget.platformBridge.launchActionStream.listen(_handleLaunchAction);
    _voiceEventSub = widget.platformBridge.voiceEventStream.listen(_onPlatformVoiceEvent);
    _nativeControlSub =
        widget.platformBridge.nativeControlActionStream.listen(_handleNativeControlAction);
    _themeSyncSub = widget.themeManager?.localChanges.listen((payload) {
      final seed = (payload['seed'] as num?)?.toInt() ?? 0xFFD2693C;
      final mode = (payload['mode'] as String?) ?? 'system';
      final useDyn = payload['use_dynamic_color'] as bool?;
      final presetId = payload['preset_id'] as String?;
      final msg = EcosystemMessage.themeSync(
        deviceId: _deviceId,
        seed: seed,
        mode: mode,
        useDynamicColor: useDyn,
        presetId: presetId,
      );
      if (_pcAuthenticated) _pcWs.send(msg);
      if (_tvAuthenticated) _tvWs.send(msg);
    });
    final pendingAction = await widget.platformBridge.consumePendingLaunchAction();
    if (pendingAction != null) {
      unawaited(_handleLaunchAction(pendingAction));
    }
    final pendingShared = await widget.platformBridge.consumePendingSharedFiles();
    if (pendingShared.isNotEmpty) {
      unawaited(_onSharedFilesReceived(pendingShared));
    }
    final pendingTexts = await widget.platformBridge.consumePendingSharedText();
    for (final item in pendingTexts) {
      unawaited(_onSharedTextReceived(item));
    }

    _pcConnSub = _pcWs.connectionState.listen((ok) {
      if (mounted) {
        setState(() {
          _pcConnected = ok;
          if (!ok) {
            _pcAuthenticated = false;
          }
        });
      }
    });
    _tvConnSub = _tvWs.connectionState.listen((ok) {
      if (mounted) {
        setState(() {
          _tvConnected = ok;
          if (!ok) {
            _tvAuthenticated = false;
          }
        });
      }
    });

    _pcInSub = _pcWs.incoming.listen((m) => _handleIncoming(m, isTv: false));
    _tvInSub = _tvWs.incoming.listen((m) => _handleIncoming(m, isTv: true));

    final savedPc = await widget.platformBridge.getSavedPeer(role: 'pc');
    if (savedPc != null && mounted) {
      await _connectPeer(savedPc);
    }

    final savedTv = await widget.platformBridge.getSavedPeer(role: 'tv');
    if (savedTv != null && mounted) {
      await _connectPeer(savedTv);
    }

    if (mounted) setState(() {});
    await _syncNativePeerStatus();
    await _discovery.start();
  }

  Future<void> _onPeersDiscovered(List<DiscoveredPeer> list) async {
    if (!mounted) return;
    setState(() => _peers = list);

    for (final peer in list) {
      final recognized = _isPeerRecognized(peer);
      if (!recognized) continue;
      if (peer.deviceType == 'tv') {
        final ipChanged = _tvPeer == null ||
            _tvPeer!.host != peer.host ||
            _tvPeer!.port != peer.port;
        if (!_tvConnected || ipChanged) {
          await _connectPeer(peer);
        }
      } else {
        final ipChanged = _pcPeer == null ||
            _pcPeer!.host != peer.host ||
            _pcPeer!.port != peer.port;
        if (!_pcConnected || ipChanged) {
          await _connectPeer(peer);
        }
      }
    }
  }

  Future<void> _onSharedFilesReceived(List<String> paths) async {
    if (paths.isEmpty || _transferService == null) return;

    // On cold start from Android Share Sheet, give saved peers a short moment to authenticate.
    for (var i = 0; i < 10; i++) {
      final pcReady =
          _pcAuthenticated && _pcPeer != null && _pcCaps.contains('files.v2');
      final tvReady =
          _tvAuthenticated && _tvPeer != null && _tvCaps.contains('files.v2');
      if (pcReady || tvReady) break;
      await Future<void>.delayed(const Duration(milliseconds: 300));
      if (!mounted) return;
    }

    final pcOk =
        _pcAuthenticated && _pcPeer != null && _pcCaps.contains('files.v2');
    final tvOk =
        _tvAuthenticated && _tvPeer != null && _tvCaps.contains('files.v2');

    String? choice;
    if (pcOk && tvOk) {
      if (!mounted) return;
      final label = paths.length == 1
          ? 'Send file to…'
          : 'Send ${paths.length} files to…';
      choice = await showModalBottomSheet<String>(
        context: context,
        showDragHandle: true,
        builder: (ctx) {
          final sheetCs = Theme.of(ctx).colorScheme;
          return SafeArea(
            child: Padding(
              padding: const EdgeInsets.fromLTRB(20, 4, 20, 24),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Text(
                    label,
                    style: TextStyle(
                      fontSize: 22,
                      fontWeight: FontWeight.w900,
                      color: sheetCs.onSurface,
                    ),
                  ),
                  const SizedBox(height: 12),
                  _peerTile(
                    icon: Icons.computer_rounded,
                    title: _pcPeer!.name,
                    subtitle: 'Encrypted transfer (${_pcPeer!.host})',
                    active: true,
                    accentBg: sheetCs.primaryContainer,
                    accentFg: sheetCs.onPrimaryContainer,
                    onTap: () => Navigator.pop(ctx, 'pc'),
                  ),
                  const SizedBox(height: 10),
                  _peerTile(
                    icon: Icons.tv_rounded,
                    title: _tvPeer!.name,
                    subtitle: 'Direct encrypted P2P (${_tvPeer!.host})',
                    active: true,
                    accentBg: sheetCs.secondaryContainer,
                    accentFg: sheetCs.onSecondaryContainer,
                    onTap: () => Navigator.pop(ctx, 'tv'),
                  ),
                ],
              ),
            ),
          );
        },
      );
      if (choice == null) {
        for (final path in paths) {
          await widget.platformBridge.deleteCachedShareFile(path);
        }
        return;
      }
    } else if (pcOk) {
      choice = 'pc';
    } else if (tvOk) {
      choice = 'tv';
    } else {
      _showToast('Connect & pair a v0.5.0 device to send shared files');
      for (final path in paths) {
        await widget.platformBridge.deleteCachedShareFile(path);
      }
      return;
    }

    final targetPeer = choice == 'tv' ? _tvPeer! : _pcPeer!;
    final targetWs = choice == 'tv' ? _tvWs : _pcWs;

    if (mounted) {
      setState(() {
        _tabIndex = 2;
        _keyboardBarOpen = false;
      });
    }

    for (final path in paths) {
      final file = File(path);
      if (!await file.exists()) continue;
      final job = await _transferService!.sendFile(
        controlWs: targetWs,
        peer: targetPeer,
        file: file,
      );
      if (job.status == TransferJobStatus.completed) {
        await widget.platformBridge.deleteCachedShareFile(path);
        await HapticFeedback.mediumImpact();
        _showToast(
          'Sent ✓ ${job.fileName}',
          actionLabel: 'Open',
          onAction: () {
            if (mounted) setState(() => _tabIndex = 2);
          },
        );
      } else if (job.status == TransferJobStatus.cancelled) {
        await widget.platformBridge.deleteCachedShareFile(path);
      }
    }
  }

  Future<void> _onSharedTextReceived(Map<String, String> item) async {
    final text = (item['text'] ?? '').trim();
    final title = (item['title'] ?? '').trim();
    if (text.isEmpty) return;

    for (var i = 0; i < 10; i++) {
      if (_pcAuthenticated) break;
      await Future<void>.delayed(const Duration(milliseconds: 300));
      if (!mounted) return;
    }

    if (!_pcAuthenticated) {
      _showToast('Connect & pair with PC to hand off link');
      return;
    }

    final urlMatch = RegExp(r'https?://[^\s<>"]+').firstMatch(text);
    if (urlMatch != null) {
      final url = urlMatch.group(0)!;
      _pcWs.send(
        EcosystemMessage.handoffActivity(
          deviceId: _deviceId,
          activityType: 'url',
          url: url,
          title: title.isNotEmpty ? title : null,
          autoOpen: true,
        ),
      );
      await HapticFeedback.lightImpact();
      _showToast('Sent ✓ Opened link on ${_pcPeer?.name ?? "PC"}');
    } else {
      _pcWs.send(
        EcosystemMessage.handoffActivity(
          deviceId: _deviceId,
          activityType: 'text',
          text: text,
          title: title.isNotEmpty ? title : null,
        ),
      );
      await HapticFeedback.lightImpact();
      _showToast('Sent ✓ Text copied to ${_pcPeer?.name ?? "PC"}');
    }
  }

  Future<void> _handleLaunchAction(String action) async {
    if (!mounted) return;
    HapticFeedback.selectionClick();
    switch (action) {
      case 'touchpad':
        setState(() {
          _homeSheetMode = false;
          _tabIndex = 0;
          _keyboardBarOpen = false;
        });
        break;
      case 'remote':
        setState(() {
          _homeSheetMode = false;
          _tabIndex = 1;
          _keyboardBarOpen = false;
        });
        break;
      case 'tv_voice_search':
        setState(() {
          _homeSheetMode = false;
          _tabIndex = 1;
          _keyboardBarOpen = false;
          _openVoiceSeq++;
        });
        break;
      case 'files':
        setState(() {
          _homeSheetMode = false;
          _tabIndex = 2;
          _keyboardBarOpen = false;
        });
        break;
      case 'send_clipboard':
        await Future<void>.delayed(const Duration(milliseconds: 250));
        for (var i = 0; i < 10; i++) {
          if (_pcAuthenticated || _tvAuthenticated) break;
          await Future<void>.delayed(const Duration(milliseconds: 250));
        }
        if (mounted) {
          await _sendPhoneClipboard();
        }
        break;
    }
  }

  Future<void> _handleNativeControlAction(Map<String, dynamic> ev) async {
    final kind = (ev['kind'] as String?) ?? '';
    switch (kind) {
      case 'media_control':
        final action = (ev['action'] as String?) ?? '';
        if (action.isEmpty) return;
        final volume = (ev['volume'] as num?)?.toDouble();
        final target = (ev['target'] as String?) ?? 'pc';
        if (target == 'tv') {
          _sendTvMediaControl(action, volume: volume);
        } else {
          _sendMediaControl(action, volume: volume);
        }
        break;
      case 'key_action':
        final key = (ev['key'] as String?) ?? '';
        if (key.isEmpty) return;
        final longPress = ev['longPress'] == true;
        final target = (ev['target'] as String?) ?? 'pc';
        final ws = (target == 'tv' && _tvAuthenticated)
            ? _tvWs
            : (_pcAuthenticated ? _pcWs : null);
        if (ws != null) {
          ws.send(
            EcosystemMessage.keyAction(_deviceId, key, longPress: longPress),
          );
        }
        break;
      case 'mouse_move':
        final dx = (ev['dx'] as num?)?.toDouble() ?? 0.0;
        final dy = (ev['dy'] as num?)?.toDouble() ?? 0.0;
        final target = (ev['target'] as String?) ?? 'pc';
        final ws = (target == 'tv' && _tvAuthenticated)
            ? _tvWs
            : (_pcAuthenticated ? _pcWs : null);
        if (ws != null) {
          ws.send(
            EcosystemMessage.mouseMove(_deviceId, dx, dy, target: target),
          );
        }
        break;
      case 'mouse_click':
        final button = (ev['button'] as String?) ?? 'left';
        final state = (ev['state'] as String?) ?? 'click';
        final target = (ev['target'] as String?) ?? 'pc';
        final ws = (target == 'tv' && _tvAuthenticated)
            ? _tvWs
            : (_pcAuthenticated ? _pcWs : null);
        if (ws != null) {
          ws.send(
            EcosystemMessage.mouseClick(
              _deviceId,
              button: button,
              state: state,
              target: target,
            ),
          );
        }
        break;
      case 'mouse_scroll':
        final dx = (ev['dx'] as num?)?.toDouble() ?? 0.0;
        final dy = (ev['dy'] as num?)?.toDouble() ?? 0.0;
        final target = (ev['target'] as String?) ?? 'pc';
        final ws = (target == 'tv' && _tvAuthenticated)
            ? _tvWs
            : (_pcAuthenticated ? _pcWs : null);
        if (ws != null) {
          ws.send(
            EcosystemMessage.mouseScroll(_deviceId, dy, dx: dx, target: target),
          );
        }
        break;
      case 'mouse_hide':
        final target = (ev['target'] as String?) ?? 'tv';
        final ws = (target == 'tv' && _tvAuthenticated)
            ? _tvWs
            : (_pcAuthenticated ? _pcWs : null);
        if (ws != null) {
          ws.send(
            EcosystemMessage.remotePointer(
              deviceId: _deviceId,
              action: 'mouse_hide',
              target: target,
            ),
          );
        }
        break;
      case 'find_pc':
        if (_pcAuthenticated) {
          _pcWs.send(
            EcosystemMessage.findDevice(
              deviceId: _deviceId,
              action: 'ring',
              target: 'pc',
              message:
                  (ev['message'] as String?) ?? 'Find My PC from Quick Settings',
            ),
          );
        }
        break;
      case 'send_clipboard':
        final text = ev['text'] as String?;
        if (text != null && text.isNotEmpty) {
          final targetWs = (_tabIndex == 1 && _tvAuthenticated)
              ? _tvWs
              : (_pcAuthenticated ? _pcWs : (_tvAuthenticated ? _tvWs : null));
          if (targetWs != null) {
            targetWs.send(EcosystemMessage.clipboardSync(_deviceId, text));
            _recordClipboardInMemory(text, 'Pixel 9');
            await HapticFeedback.lightImpact();
            final targetName = targetWs == _tvWs
                ? (_tvPeer?.name ?? 'Android TV')
                : (_pcPeer?.name ?? 'Linux PC');
            _showToast('Sent ✓ Clipboard pushed to $targetName');
          }
        } else {
          await _sendPhoneClipboard();
        }
        break;
    }
  }

  void _onPlatformVoiceEvent(Map<String, dynamic> ev) {
    final activeSid = _voiceSessionId;
    final evSid = ev['sessionId'] as String?;
    if (activeSid == null || evSid != activeSid) return;

    final kind = (ev['event'] as String?) ?? '';
    switch (kind) {
      case 'rms':
        final db = (ev['rmsDb'] as num?)?.toDouble() ?? -60.0;
        if (db > _voicePeakDb) _voicePeakDb = db;
        if (_pcAuthenticated) {
          _pcWs.send(
            EcosystemMessage.tvVoiceSearch(
              deviceId: _deviceId,
              action: 'rms',
              sessionId: activeSid,
              micSource: 'phone',
              rmsDb: db,
            ),
          );
        }
        break;
      case 'partial':
        final txt = (ev['query'] as String?) ?? '';
        if (mounted) setState(() => _voicePartial = txt);
        if (_pcAuthenticated) {
          _pcWs.send(
            EcosystemMessage.tvVoiceSearch(
              deviceId: _deviceId,
              action: 'partial',
              sessionId: activeSid,
              query: txt,
              micSource: 'phone',
            ),
          );
        }
        break;
      case 'result':
        final txt = (ev['query'] as String?) ?? '';
        _voiceSessionId = null;
        if (mounted) {
          setState(() {
            _voiceStatus = 'idle';
            _voicePartial = txt;
          });
        }
        final voiceTargetWs = _tvAuthenticated
            ? _tvWs
            : (_pcAuthenticated ? _pcWs : null);
        if (voiceTargetWs != null) {
          voiceTargetWs.send(
            EcosystemMessage.tvVoiceSearch(
              deviceId: _deviceId,
              action: 'submit',
              sessionId: activeSid,
              query: txt,
              micSource: 'phone',
              rmsDb: _voicePeakDb,
            ),
          );
        }
        break;
      case 'error':
        final msg = (ev['message'] as String?) ?? 'Phone mic unavailable';
        _voiceSessionId = null;
        if (mounted) setState(() => _voiceStatus = 'idle');
        if (_pcAuthenticated) {
          _pcWs.send(
            EcosystemMessage.tvVoiceSearch(
              deviceId: _deviceId,
              action: 'unavailable',
              sessionId: activeSid,
              message: msg,
            ),
          );
        }
        break;
    }
  }

  void _sendMediaControl(String action, {double? volume}) {
    HapticFeedback.selectionClick();
    unawaited(
      _sendRemoteMessage(
        EcosystemMessage.mediaControl(
          deviceId: _deviceId,
          action: action,
          volume: volume,
          target: 'pc',
        ),
        target: 'pc',
      ),
    );
  }

  void _sendTvMediaControl(String action, {double? volume}) {
    HapticFeedback.selectionClick();
    unawaited(
      _sendRemoteMessage(
        EcosystemMessage.mediaControl(
          deviceId: _deviceId,
          action: action,
          volume: volume,
          target: 'tv',
        ),
        target: 'tv',
      ),
    );
  }

  void _showToast(
    String message, {
    String? actionLabel,
    VoidCallback? onAction,
  }) {
    if (!mounted) return;
    ScaffoldMessenger.of(context)
      ..hideCurrentSnackBar()
      ..showSnackBar(
        SnackBar(
          content: Text(message),
          duration: Duration(seconds: actionLabel != null ? 4 : 2),
          action: actionLabel != null && onAction != null
              ? SnackBarAction(
                  label: actionLabel,
                  textColor: Theme.of(context).colorScheme.primaryContainer,
                  onPressed: onAction,
                )
              : null,
        ),
      );
  }

  void _recordClipboardInMemory(String text, String source) {
    if (text.trim().isEmpty || !mounted) return;
    setState(() {
      _recentClipboard.push(text, source: source);
    });
  }

  Future<void> _copyRecentClipboardItem(RecentClipboardItem item) async {
    await Clipboard.setData(ClipboardData(text: item.text));
    _showToast('Copied to clipboard');
  }

  Future<void> _sendRecentClipboardItem(RecentClipboardItem item) async {
    final target = _activeTarget == 'tv' ? 'tv' : 'pc';
    final ok = await _sendRemoteMessage(
      EcosystemMessage.clipboardSync(_deviceId, item.text),
      target: target,
    );
    if (ok) {
      await HapticFeedback.lightImpact();
      final label = target == 'tv'
          ? (_tvPeer?.name ?? 'Smart TV')
          : (_pcPeer?.name ?? 'CachyOS');
      _showToast('Sent to $label');
    } else {
      _showToast('Connect a device first');
    }
  }

  void _controlActiveMedia(String action, {double? volume}) {
    if (_activeTarget == 'tv') {
      _sendTvMediaControl(action, volume: volume);
    } else if (_activeTarget == 'pc') {
      _sendMediaControl(action, volume: volume);
    } else {
      _showToast('Use phone volume keys for local media');
    }
  }

  Future<void> _rescanMdns() async {
    try {
      await _discovery.stop();
      await _discovery.start();
      await _syncNativePeerStatus();
      _showToast('Scanning LAN for devices…');
    } catch (_) {
      _showToast('mDNS rescan unavailable');
    }
  }

  Future<void> _sendPhoneClipboard() async {
    HapticFeedback.mediumImpact();
    final targetWs = (_tabIndex == 1 && _tvAuthenticated)
        ? _tvWs
        : (_pcAuthenticated ? _pcWs : (_tvAuthenticated ? _tvWs : null));
    if (targetWs == null) {
      _showToast('Connect & pair a device first');
      _openEcosystemSheet();
      return;
    }
    final data = await Clipboard.getData(Clipboard.kTextPlain);
    final text = data?.text ?? '';
    if (text.isEmpty) {
      _showToast('Phone clipboard is empty');
      return;
    }
    targetWs.send(EcosystemMessage.clipboardSync(_deviceId, text));
    _recordClipboardInMemory(text, 'Pixel 9');
    await HapticFeedback.lightImpact();
    final targetName =
        targetWs == _tvWs ? (_tvPeer?.name ?? 'Android TV') : (_pcPeer?.name ?? 'Linux PC');
    _showToast('Sent ✓ Clipboard pushed to $targetName');
  }

  Future<void> _handleIncoming(EcosystemMessage msg, {required bool isTv}) async {
    final ws = isTv ? _tvWs : _pcWs;

    if (msg.type == 'discovery_beacon') {
      final stableId = msg.deviceId;
      final devType =
          (msg.fields['device_type'] as String?) ?? (isTv ? 'tv' : 'pc');
      final existing = devType == 'tv' ? _tvPeer : _pcPeer;
      final name = (msg.fields['device_name'] as String?) ??
          existing?.name ??
          (devType == 'tv' ? 'Android TV' : 'Linux PC');
      final fp = (msg.fields['fingerprint'] as String?) ?? '';
      final host =
          existing?.host ?? (msg.fields['ip'] as String?) ?? '127.0.0.1';
      final port =
          existing?.port ?? (msg.fields['port'] as num?)?.toInt() ?? 8900;

      final upgraded = DiscoveredPeer(
        deviceId: stableId,
        name: name,
        deviceType: devType,
        host: host,
        port: port,
        fingerprint: fp,
      );

      if (mounted) {
        setState(() {
          if (devType == 'tv') {
            _tvPeer = upgraded;
          } else {
            _pcPeer = upgraded;
          }
        });
      }

      await widget.platformBridge.configureBackgroundLink(
        peer: upgraded,
        deviceId: _deviceId,
        privateSeedB64: _privateSeed,
        role: devType == 'tv' ? 'tv' : 'pc',
      );
    } else if (msg.type == 'auth_challenge') {
      final nonceB64 = msg.fields['nonce'] as String?;
      final srvEphB64 = msg.fields['ephemeral_pubkey'] as String?;
      final srvPubB64 = msg.fields['server_pubkey'] as String?;
      final srvSigB64 = msg.fields['server_signature'] as String?;
      if (nonceB64 == null ||
          srvEphB64 == null ||
          srvPubB64 == null ||
          srvSigB64 == null) {
        return;
      }

      final srvNonce = base64Decode(nonceB64);
      final srvEph = base64Decode(srvEphB64);
      final srvPub = base64Decode(srvPubB64);
      final srvFp = await SecureChannelDart.sha256Fingerprint(srvPub);

      final srvProto = ProtocolVersion.tryFromJson(msg.fields['proto']);
      final srvCaps = (msg.fields['caps'] as List?)?.cast<String>();
      final srvHelloHash = (srvProto != null && srvCaps != null)
          ? await SecureChannelDart.helloCapsHash(srvProto, srvCaps)
          : null;

      final sigOk = await SecureChannelDart.verifyServerHandshake(
        serverDeviceId: msg.deviceId,
        serverPubKeyB64: srvPubB64,
        serverNonce: srvNonce,
        serverEphemeralPub: srvEph,
        serverSignatureB64: srvSigB64,
        serverHelloHash: srvHelloHash,
      );
      if (!sigOk) {
        ws.disconnect();
        _showToast('Security alert: server signature verification failed');
        return;
      }

      final pendingPin = isTv ? _pendingTvPin : _pendingPcPin;
      if (await widget.platformBridge.isCircleRevoked(msg.deviceId)) {
        await _pairing.revokeTrustedPeer(msg.deviceId);
        ws.disconnect();
        _showToast('Security alert: device revoked by Trust Circle');
        return;
      }
      var pinnedKey = await _pairing.getPinnedPeerPublicKey(msg.deviceId);
      final expectedPeer = isTv ? _tvPeer : _pcPeer;
      final rawCert = msg.fields['device_cert'];
      if (pinnedKey == null && pendingPin == null && rawCert is Map) {
        final certMap = Map<String, dynamic>.from(rawCert);
        final circleOk = await widget.platformBridge.verifyServerCertificate(
          msg.deviceId,
          srvPubB64,
          certMap,
        );
        if (circleOk) {
          await _pairing.saveTrustedPeer(msg.deviceId, srvPubB64);
          await widget.platformBridge.savePinnedServerKey(msg.deviceId, srvPubB64);
          await _reloadTrustCache();
          pinnedKey = srvPubB64;
        }
      }
      if (pinnedKey != null && pinnedKey != srvPubB64) {
        ws.disconnect();
        _showToast(
          'Server key changed — remove this device from Trusted Devices and re-pair via QR/PIN',
        );
        return;
      }
      if (pinnedKey != null) {
        await widget.platformBridge.savePinnedServerKey(msg.deviceId, srvPubB64);
      }
      if (pinnedKey == null &&
          expectedPeer != null &&
          expectedPeer.fingerprint.length == 16 &&
          expectedPeer.fingerprint != srvFp) {
        ws.disconnect();
        _showToast('Security alert: QR fingerprint mismatch ($srvFp)');
        return;
      }

      final cliHelloHash = await SecureChannelDart.helloCapsHash(
        ProtocolVersion.current,
        kDefaultClientCaps,
      );
      final (channel, cliEphB64, cliNonceB64) =
          await SecureChannelDart.establishClientChannel(
        serverDeviceId: msg.deviceId,
        serverEd25519Pub: srvPub,
        serverNonce: srvNonce,
        serverX25519Pub: srvEph,
        serverHelloHash: srvHelloHash,
        clientHelloHash: srvHelloHash != null ? cliHelloHash : null,
      );
      ws.sendPlaintextHandshake(
        EcosystemMessage.keyExchange(
          deviceId: _deviceId,
          ephemeralPubkey: cliEphB64,
          clientNonce: cliNonceB64,
          proto: ProtocolVersion.current,
          caps: kDefaultClientCaps,
        ),
      );
      ws.attachSecureChannel(channel);

      final signature = await _pairing.signBytesBase64(channel.channelBinding);
      if (pendingPin != null && pendingPin.length == 6) {
        if (isTv) {
          _pendingTvPin = null;
        } else {
          _pendingPcPin = null;
        }
        ws.send(
          EcosystemMessage.pairRequest(
            deviceId: _deviceId,
            pin: pendingPin,
            deviceName: 'Pixel Phone',
            deviceType: 'phone',
            publicKey: _publicKey,
            signature: signature,
          ),
        );
      } else {
        final myCert = await widget.platformBridge.getMyDeviceCertificate(_deviceId);
        ws.send(
          EcosystemMessage.authResponse(
            deviceId: _deviceId,
            signature: signature,
            deviceCert: myCert,
          ),
        );
      }
    } else if (msg.type == 'auth_result') {
      final ok = msg.fields['authenticated'] == true;
      final caps = (msg.fields['negotiated_caps'] as List?)?.cast<String>();
      if (mounted) {
        setState(() {
          if (isTv) {
            _tvAuthenticated = ok;
            if (caps != null) _tvCaps = caps;
          } else {
            _pcAuthenticated = ok;
            if (caps != null) _pcCaps = caps;
          }
        });
      }
      final tm = widget.themeManager;
      if (ok && tm != null && (caps?.contains('theme_sync') ?? false)) {
        final payload = tm.toSyncPayload();
        ws.send(
          EcosystemMessage.themeSync(
            deviceId: _deviceId,
            seed: (payload['seed'] as num).toInt(),
            mode: payload['mode'] as String,
            useDynamicColor: payload['use_dynamic_color'] as bool?,
            presetId: payload['preset_id'] as String?,
          ),
        );
      }
    } else if (msg.type == 'pair_response') {
      final accepted = msg.fields['accepted'] == true;
      final peerKey = msg.fields['public_key'] as String?;
      final caps = (msg.fields['negotiated_caps'] as List?)?.cast<String>();
      final reason = msg.fields['reason'] as String?;
      final stablePeerId = msg.deviceId;
      if (accepted && peerKey != null && stablePeerId.isNotEmpty) {
        await _pairing.saveTrustedPeer(stablePeerId, peerKey);
        await widget.platformBridge.savePinnedServerKey(stablePeerId, peerKey);
        final rawSync = msg.fields['trust_circle_sync'];
        if (rawSync is Map) {
          await _applyTrustCirclePayload(Map<String, dynamic>.from(rawSync));
        } else {
          await _reloadTrustCache();
        }
        if (mounted) {
          setState(() {
            if (isTv) {
              _tvAuthenticated = true;
              if (caps != null) _tvCaps = caps;
            } else {
              _pcAuthenticated = true;
              if (caps != null) _pcCaps = caps;
            }
          });
        }
        _showToast('Paired & encrypted link active');
        final activePeer = isTv ? _tvPeer : _pcPeer;
        if (activePeer != null) {
          await widget.platformBridge.configureBackgroundLink(
            peer: activePeer,
            deviceId: _deviceId,
            privateSeedB64: _privateSeed,
            role: isTv ? 'tv' : 'pc',
          );
          await widget.platformBridge.ensureNativePeersConnected();
        }
      } else if (!accepted && reason != null && reason.isNotEmpty) {
        _showToast('Pairing failed: $reason');
      }
    } else if (msg.type == 'clipboard_sync' && !isTv) {
      final mime = (msg.fields['mime_type'] as String?) ?? 'text/plain';
      final payload = (msg.fields['payload'] as String?) ?? '';
      if (!mime.startsWith('image/') && payload.isNotEmpty) {
        _recordClipboardInMemory(payload, _pcPeer?.name ?? 'CachyOS');
        await widget.platformBridge.applyRemoteClipboard(payload);
      }
    } else if (msg.type == 'transfer_offer' &&
        (msg.fields['direction'] as String?) == 'download') {
      final peer = isTv ? _tvPeer : _pcPeer;
      final transferId = msg.fields['transfer_id'] as String?;
      final name = (msg.fields['name'] as String?) ?? 'file.bin';
      final size = (msg.fields['size'] as num?)?.toInt() ?? 0;
      final chunkSize = (msg.fields['chunk_size'] as num?)?.toInt() ?? (256 * 1024);
      final transferSvc = _transferService;
      if (peer != null &&
          transferSvc != null &&
          transferId != null &&
          transferId.isNotEmpty) {
        _showToast('Receiving "$name" from ${peer.name}…');
        unawaited(
          transferSvc
              .receiveDownloadOffer(
                peer: peer,
                transferId: transferId,
                fileName: name,
                totalBytes: size,
                chunkSize: chunkSize,
                onSaveToDownloads: (tempPath, finalName) =>
                    widget.platformBridge.saveFileToDownloads(
                  sourcePath: tempPath,
                  fileName: finalName,
                ),
              )
              .then((job) {
            if (!mounted) return;
            if (job.status == TransferJobStatus.completed) {
              _showToast('Saved "$name" to Downloads/Ecosystem');
            } else if (job.status == TransferJobStatus.failed) {
              _showToast('Receive failed: ${job.errorMessage ?? 'unknown error'}');
            }
          }),
        );
      }
    } else if (msg.type == 'media_state') {
      final target = (msg.fields['target'] as String?) ?? (isTv ? 'tv' : 'pc');
      if (target == 'phone') return;
      final incomingPlayer = (msg.fields['player'] as String?) ?? '';
      final incomingStatus = (msg.fields['status'] as String?) ?? 'stopped';
      final incomingTitle = (msg.fields['title'] as String?) ?? '';
      final isTvVolumeOnlyPush = target == 'tv' &&
          incomingPlayer == 'Android TV' &&
          incomingStatus == 'stopped' &&
          incomingTitle.isEmpty &&
          _tvMedia != null;
      final mergedMedia = isTvVolumeOnlyPush
          ? <String, dynamic>{
              ..._tvMedia!,
              if (msg.fields['volume'] != null) 'volume': msg.fields['volume'],
              if (msg.fields['muted'] != null) 'muted': msg.fields['muted'],
            }
          : Map<String, dynamic>.from(msg.fields);
      if (mounted) {
        setState(() {
          if (target == 'tv') {
            _tvMedia = mergedMedia;
          } else {
            _pcMedia = mergedMedia;
          }
        });
      }
      unawaited(
        widget.platformBridge.updateRemoteMediaSession(
          mergedMedia,
          target: target,
        ),
      );
    } else if (msg.type == 'camera_stream_control' && !isTv) {
      final action = (msg.fields['action'] as String?) ?? '';
      final facing = (msg.fields['facing'] as String?) ?? 'back';
      if (action == 'start') {
        final ok =
            await widget.platformBridge.startContinuityCamera(facing: facing);
        if (mounted) {
          setState(() => _cameraStreaming = ok);
          _showToast(
            ok
                ? 'Streaming Continuity Camera to PC'
                : 'Grant Camera permission on Phone to stream webcam',
          );
        }
      } else if (action == 'stop') {
        await widget.platformBridge.stopContinuityCamera();
        if (mounted) setState(() => _cameraStreaming = false);
      } else if (action == 'switch_lens') {
        await widget.platformBridge.switchCameraLens();
      }
    } else if (msg.type == 'mic_stream_control' && !isTv) {
      final action = (msg.fields['action'] as String?) ?? '';
      if (action == 'start') {
        final ok = await widget.platformBridge.startContinuityMic();
        if (mounted) {
          setState(() => _micStreaming = ok);
          _showToast(
            ok
                ? 'Streaming Continuity Mic to PC'
                : 'Grant Microphone permission on Phone',
          );
        }
      } else if (action == 'stop') {
        await widget.platformBridge.stopContinuityMic();
        if (mounted) setState(() => _micStreaming = false);
      }
    } else if (msg.type == 'find_device' && !isTv) {
      final action = (msg.fields['action'] as String?) ?? '';
      final target = (msg.fields['target'] as String?) ?? 'phone';
      if (target == 'phone' || target.isEmpty) {
        if (action == 'ring') {
          final txt = (msg.fields['message'] as String?) ?? 'Find My Phone from PC';
          await widget.platformBridge.startFindDeviceAlarm(message: txt);
          if (mounted) {
            setState(() {
              _findRinging = true;
              _findMessage = txt;
            });
          }
        } else if (action == 'stop') {
          await widget.platformBridge.stopFindDeviceAlarm();
          if (mounted) setState(() => _findRinging = false);
        }
      }
    } else if (msg.type == 'camera_capture' && !isTv) {
      if ((msg.fields['action'] as String?) == 'request') {
        final mode = (msg.fields['mode'] as String?) ?? 'photo';
        final facing = (msg.fields['facing'] as String?) ?? 'back';
        final ok = await widget.platformBridge.capturePhotoToPc(
          mode: mode,
          facing: facing,
        );
        _showToast(
          ok
              ? (mode == 'document'
                  ? 'Scanning document to PC...'
                  : 'Capturing photo to PC...')
              : 'Grant Camera permission on Phone',
        );
      }
    } else if (msg.type == 'storage_list_request' && !isTv) {
      if ((msg.fields['action'] as String?) == 'pull') {
        final folder = (msg.fields['folder'] as String?) ?? 'camera';
        final relPath = (msg.fields['rel_path'] as String?) ?? '';
        if (relPath.isNotEmpty) {
          final staged = await widget.platformBridge.stageStorageFile(folder, relPath);
          if (staged != null && staged.isNotEmpty) {
            _showToast('Sending $relPath to PC (Encrypted)...');
            await _onSharedFilesReceived([staged]);
          } else {
            _showToast('Could not read $relPath from Phone');
          }
        }
      }
    } else if (msg.type == 'universal_control_state' && !isTv) {
      final active = msg.fields['active'] == true;
      final target = (msg.fields['target'] as String?) ?? 'phone';
      if (target == 'phone' || !active) {
        if (mounted) {
          setState(() {
            _ucCursorActive = active;
            final cx = msg.fields['cursor_x'];
            final cy = msg.fields['cursor_y'];
            if (cx is num) _ucCursorX = cx.toDouble().clamp(0.0, 1.0);
            if (cy is num) _ucCursorY = cy.toDouble().clamp(0.0, 1.0);
          });
        }
      }
    } else if (msg.type == 'tv_voice_search' && !isTv) {
      final act = (msg.fields['action'] as String?) ?? '';
      final sid = (msg.fields['session_id'] as String?) ?? '';
      final lang = msg.fields['language'] as String?;
      if (act == 'listen' && sid.isNotEmpty) {
        _voiceSessionId = sid;
        _voicePeakDb = -90.0;
        if (mounted) {
          setState(() {
            _voiceStatus = 'listening';
            _voicePartial = '';
          });
        }
        final ok = await widget.platformBridge.startTvVoiceListening(
          sessionId: sid,
          language: lang,
        );
        if (!ok) {
          _voiceSessionId = null;
          if (mounted) setState(() => _voiceStatus = 'idle');
          if (_pcAuthenticated) {
            _pcWs.send(
              EcosystemMessage.tvVoiceSearch(
                deviceId: _deviceId,
                action: 'unavailable',
                sessionId: sid,
                message: 'Grant Microphone permission on Phone',
              ),
            );
          }
        }
      } else if (act == 'transcribe_pcm' && sid.isNotEmpty) {
        final b64 = (msg.fields['audio_pcm_b64'] as String?) ?? '';
        final sr = (msg.fields['sample_rate'] as num?)?.toInt() ?? 16000;
        final res = await widget.platformBridge.transcribePcmForTvVoice(
          sessionId: sid,
          pcmB64: b64,
          sampleRate: sr,
          language: lang,
        );
        if (_pcAuthenticated) {
          _pcWs.send(
            EcosystemMessage.tvVoiceSearch(
              deviceId: _deviceId,
              action: 'transcribe_result',
              sessionId: sid,
              query: (res?['query'] as String?) ?? '',
              micSource: 'pc',
              message: res?['error'] as String?,
            ),
          );
        }
      } else if (act == 'stop') {
        if (sid.isEmpty || sid == _voiceSessionId) {
          _voiceSessionId = null;
          await widget.platformBridge.stopTvVoiceListening();
          if (mounted) setState(() => _voiceStatus = 'idle');
        }
      }
    } else if (msg.type == 'trust_circle_sync') {
      await _applyTrustCirclePayload(Map<String, dynamic>.from(msg.fields));
    } else if (msg.type == 'theme_sync') {
      if (msg.deviceId != _deviceId) {
        final rawSeed = (msg.fields['seed'] as num?)?.toInt();
        final rawMode = msg.fields['mode'] as String?;
        if (rawSeed != null && rawMode != null) {
          await widget.themeManager?.applyRemoteThemeSync(
            seed: rawSeed,
            mode: rawMode,
            useDynamicColor: msg.fields['use_dynamic_color'] as bool?,
            presetId: msg.fields['preset_id'] as String?,
          );
        }
      }
    } else if (msg.type == 'desk_apps_response') {
      final rawApps = msg.fields['apps'];
      if (rawApps is List) {
        final parsed = rawApps
            .whereType<Map>()
            .map((e) => DeskAppItem.fromJson(Map<String, dynamic>.from(e)))
            .where((a) => a.desktopId.isNotEmpty)
            .toList();
        _deskApps = parsed;
        if (!_deskAppsCtrl.isClosed) _deskAppsCtrl.add(parsed);
      }
    } else if (msg.type == 'desk_capture_result') {
      final rec = msg.fields['recording'];
      if (rec is bool && mounted) {
        setState(() => _deskRecording = rec);
      }
      if (!_deskCaptureCtrl.isClosed) {
        _deskCaptureCtrl.add(Map<String, dynamic>.from(msg.fields));
      }
    } else if (msg.type == 'error') {
      final code = (msg.fields['code'] as String?) ?? 'ERROR';
      final errMsg = (msg.fields['message'] as String?) ?? 'Protocol error';
      _showToast('$code: $errMsg');
    }
  }

  Future<void> _connectPeer(
    DiscoveredPeer peer, {
    String? pin,
    bool autoSendIdentity = false,
  }) async {
    final isTv = peer.deviceType == 'tv';
    final ws = isTv ? _tvWs : _pcWs;

    if (pin != null && pin.length == 6) {
      if (isTv) {
        _pendingTvPin = pin;
      } else {
        _pendingPcPin = pin;
      }
    }

    if (mounted) {
      setState(() {
        if (isTv) {
          _tvPeer = peer;
          _tvAuthenticated = false;
        } else {
          _pcPeer = peer;
          _pcAuthenticated = false;
        }
      });
    }

    ws.connect(peer.wsUri);
    await widget.platformBridge.configureBackgroundLink(
      peer: peer,
      deviceId: _deviceId,
      privateSeedB64: _privateSeed,
      role: isTv ? 'tv' : 'pc',
    );
  }

  Future<void> _connectAndPair(DiscoveredPeer peer) async {
    final alreadyTrusted = await _pairing.isPeerTrusted(
      peer.deviceId,
      fingerprint: peer.fingerprint,
    );
    if (alreadyTrusted) {
      await _connectPeer(peer);
      return;
    }

    if (!mounted) return;
    final pinController = TextEditingController();
    final pin = await showDialog<String>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text('Pair with ${peer.name}'),
        content: TextField(
          controller: pinController,
          keyboardType: TextInputType.number,
          maxLength: 6,
          decoration: InputDecoration(
            labelText: peer.deviceType == 'tv'
                ? '6-digit PIN shown on TV'
                : '6-digit PIN shown on PC',
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(ctx, pinController.text.trim()),
            child: const Text('Pair'),
          ),
        ],
      ),
    );
    if (pin == null || pin.length != 6) return;
    await _connectPeer(peer, pin: pin);
  }

  Future<void> _showManualConnectDialog() async {
    final uriController = TextEditingController();
    final hostController = TextEditingController();
    final portController = TextEditingController(text: '8900');
    final pinController = TextEditingController();
    String selectedType = 'pc';

    final confirmed = await showDialog<bool>(
      context: context,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setModalState) => AlertDialog(
          title: const Text('Connect Manually'),
          content: SingleChildScrollView(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                SegmentedButton<String>(
                  segments: const [
                    ButtonSegment(
                      value: 'pc',
                      label: Text('PC'),
                      icon: Icon(Icons.computer),
                    ),
                    ButtonSegment(
                      value: 'tv',
                      label: Text('Android TV'),
                      icon: Icon(Icons.tv),
                    ),
                  ],
                  selected: {selectedType},
                  onSelectionChanged: (s) =>
                      setModalState(() => selectedType = s.first),
                ),
                const SizedBox(height: 12),
                TextField(
                  controller: uriController,
                  decoration: const InputDecoration(
                    labelText: 'Pair Link (optional)',
                  ),
                ),
                const SizedBox(height: 10),
                TextField(
                  controller: hostController,
                  decoration: InputDecoration(
                    labelText: '${selectedType == "tv" ? "TV" : "PC"} LAN IP',
                    hintText:
                        selectedType == 'tv' ? '192.168.1.245' : '192.168.1.6',
                  ),
                ),
                const SizedBox(height: 10),
                Row(
                  children: [
                    Expanded(
                      child: TextField(
                        controller: portController,
                        keyboardType: TextInputType.number,
                        decoration: const InputDecoration(labelText: 'Port'),
                      ),
                    ),
                    const SizedBox(width: 8),
                    Expanded(
                      child: TextField(
                        controller: pinController,
                        keyboardType: TextInputType.number,
                        maxLength: 6,
                        decoration:
                            const InputDecoration(labelText: 'PIN (optional)'),
                      ),
                    ),
                  ],
                ),
              ],
            ),
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(ctx, false),
              child: const Text('Cancel'),
            ),
            FilledButton(
              onPressed: () => Navigator.pop(ctx, true),
              child: const Text('Link'),
            ),
          ],
        ),
      ),
    );

    if (confirmed != true) return;

    final parsedQr = PairingQrPayload.tryParse(uriController.text);
    if (parsedQr != null) {
      await _connectPeer(parsedQr.peer, pin: parsedQr.pin);
      return;
    }

    final host = hostController.text.trim();
    final port = int.tryParse(portController.text.trim()) ?? 8900;
    final pin = pinController.text.trim();
    if (host.isEmpty) return;

    final peer = DiscoveredPeer(
      deviceId: '$host:$port',
      name: selectedType == 'tv' ? 'Android TV ($host)' : 'PC ($host)',
      deviceType: selectedType,
      host: host,
      port: port,
      fingerprint: 'manual',
    );
    await _connectPeer(
      peer,
      pin: pin.length == 6 ? pin : null,
      autoSendIdentity: pin.length != 6,
    );
  }

  void _openEcosystemSheet() {
    HapticFeedback.selectionClick();
    unawaited(_refreshAutomationSettings());
    showModalBottomSheet(
      context: context,
      showDragHandle: true,
      isScrollControlled: true,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setSheetState) {
          final cs = Theme.of(ctx).colorScheme;
          final tm = widget.themeManager;
          return SafeArea(
            child: SingleChildScrollView(
              padding: const EdgeInsets.fromLTRB(20, 4, 20, 24),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Row(
                    mainAxisAlignment: MainAxisAlignment.spaceBetween,
                    children: [
                      Text(
                        widget.l10n.t('mesh.title'),
                        style: TextStyle(
                          fontSize: 24,
                          fontWeight: FontWeight.w900,
                          letterSpacing: -0.5,
                          color: cs.onSurface,
                        ),
                      ),
                      FilledButton.icon(
                        style: FilledButton.styleFrom(
                          backgroundColor: cs.primary,
                          foregroundColor: cs.onPrimary,
                        ),
                        onPressed: () {
                          Navigator.pop(ctx);
                          _showManualConnectDialog();
                        },
                        icon: const Icon(Icons.add_link_rounded, size: 18),
                        label: const Text('Pair / IP'),
                      ),
                    ],
                  ),
                  const SizedBox(height: 8),
                  Container(
                    padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
                    decoration: BoxDecoration(
                      color: cs.cardSurface,
                      borderRadius: BorderRadius.circular(18),
                      border: Border.all(color: cs.cardBorder),
                    ),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        Row(
                          mainAxisAlignment: MainAxisAlignment.spaceBetween,
                          children: [
                            Text(
                              'Ed25519 Identity',
                              style: TextStyle(
                                fontSize: 12,
                                fontWeight: FontWeight.w700,
                                color: cs.onSurfaceVariant,
                              ),
                            ),
                            Text(
                              middleTruncate(_publicKey, maxChars: 18),
                              style: TextStyle(
                                fontFamily: 'monospace',
                                fontSize: 11,
                                color: cs.onSurface,
                              ),
                            ),
                          ],
                        ),
                        if (_pcPeer != null) ...[
                          const SizedBox(height: 4),
                          Row(
                            mainAxisAlignment: MainAxisAlignment.spaceBetween,
                            children: [
                              Text(
                                _pcPeer!.name,
                                style: TextStyle(
                                  fontSize: 12,
                                  color: cs.onSurfaceVariant,
                                ),
                              ),
                              Text(
                                '${_pcPeer!.host}:${_pcPeer!.port}',
                                style: TextStyle(
                                  fontFamily: 'monospace',
                                  fontSize: 11,
                                  color: cs.onSurface,
                                ),
                              ),
                            ],
                          ),
                        ],
                        if (_tvPeer != null) ...[
                          const SizedBox(height: 4),
                          Row(
                            mainAxisAlignment: MainAxisAlignment.spaceBetween,
                            children: [
                              Text(
                                _tvPeer!.name,
                                style: TextStyle(
                                  fontSize: 12,
                                  color: cs.onSurfaceVariant,
                                ),
                              ),
                              Text(
                                '${_tvPeer!.host}:${_tvPeer!.port}',
                                style: TextStyle(
                                  fontFamily: 'monospace',
                                  fontSize: 11,
                                  color: cs.onSurface,
                                ),
                              ),
                            ],
                          ),
                        ],
                        const SizedBox(height: 8),
                        OutlinedButton.icon(
                          onPressed: () {
                            unawaited(_rescanMdns());
                          },
                          icon: const Icon(Icons.radar_rounded, size: 18),
                          label: const Text('Rescan mDNS'),
                        ),
                      ],
                    ),
                  ),
                  const SizedBox(height: 4),
                  Text(
                    widget.l10n.t('mesh.subtitle'),
                    style: TextStyle(
                      fontSize: 13,
                      fontWeight: FontWeight.w600,
                      color: cs.onSurfaceVariant,
                    ),
                  ),
                  if (tm != null) ...[
                    const SizedBox(height: 14),
                    Text(
                      'M3 EXPRESSIVE THEME',
                      style: TextStyle(
                        fontSize: 11,
                        fontWeight: FontWeight.w800,
                        letterSpacing: 1.0,
                        color: cs.primary,
                      ),
                    ),
                    const SizedBox(height: 6),
                    SwitchListTile.adaptive(
                      contentPadding: EdgeInsets.zero,
                      title: Text(
                        'Material 3 Expressive Theme Sync',
                        style: TextStyle(
                          fontWeight: FontWeight.w800,
                          color: cs.onSurface,
                        ),
                      ),
                      subtitle: Text(
                        tm.themeSyncEnabled
                            ? 'Synced automatically across devices'
                            : 'Local theme only',
                        style: TextStyle(
                          fontSize: 12,
                          color: cs.onSurfaceVariant,
                        ),
                      ),
                      value: tm.themeSyncEnabled,
                      onChanged: (v) async {
                        await tm.setThemeSyncEnabled(v);
                        setSheetState(() {});
                      },
                    ),
                    const SizedBox(height: 8),
                    SegmentedButton<ThemeMode>(
                      segments: const [
                        ButtonSegment(
                          value: ThemeMode.system,
                          label: Text('System'),
                          icon: Icon(Icons.brightness_auto_rounded, size: 16),
                        ),
                        ButtonSegment(
                          value: ThemeMode.light,
                          label: Text('Light'),
                          icon: Icon(Icons.light_mode_rounded, size: 16),
                        ),
                        ButtonSegment(
                          value: ThemeMode.dark,
                          label: Text('Dark'),
                          icon: Icon(Icons.dark_mode_rounded, size: 16),
                        ),
                      ],
                      selected: {tm.themeMode},
                      onSelectionChanged: (sel) async {
                        await tm.setThemeMode(sel.first);
                        setSheetState(() {});
                      },
                    ),
                    const SizedBox(height: 6),
                    SwitchListTile.adaptive(
                      contentPadding: EdgeInsets.zero,
                      secondary: tm.capturedDynamicSeed != null
                          ? CircleAvatar(
                              backgroundColor: Color(tm.capturedDynamicSeed!),
                              radius: 12,
                            )
                          : null,
                      title: Text(
                        'Dynamic Wallpaper Color (Material You)',
                        style: TextStyle(
                          fontWeight: FontWeight.w800,
                          color: cs.onSurface,
                        ),
                      ),
                      subtitle: Text(
                        tm.useDynamicColor
                            ? (tm.capturedDynamicSeed != null
                                ? 'Captured system wallpaper seed active'
                                : 'Android 12+ wallpaper seed active')
                            : 'Using selected seed palette below',
                        style: TextStyle(
                          fontSize: 12,
                          color: cs.onSurfaceVariant,
                        ),
                      ),
                      value: tm.useDynamicColor,
                      onChanged: (v) async {
                        await tm.setUseDynamicColor(v);
                        setSheetState(() {});
                      },
                    ),
                    const SizedBox(height: 6),
                    Wrap(
                      spacing: 8,
                      runSpacing: 8,
                      children: [
                        for (final preset in kEcosystemColorPresets)
                          ChoiceChip(
                            avatar: CircleAvatar(
                              backgroundColor: preset.seedColor,
                              radius: 9,
                            ),
                            label: Text(
                              preset.name,
                              style: const TextStyle(
                                fontSize: 12,
                                fontWeight: FontWeight.w700,
                              ),
                            ),
                            selected: !tm.useDynamicColor &&
                                (tm.presetId == preset.id ||
                                    tm.seedValue == preset.seedArgb),
                            onSelected: (_) async {
                              await tm.selectPreset(preset);
                              setSheetState(() {});
                            },
                          ),
                      ],
                    ),
                  ],
                const SizedBox(height: 14),
                Text(
                  widget.l10n.t('scenes.title'),
                  style: TextStyle(
                    fontSize: 11,
                    fontWeight: FontWeight.w800,
                    letterSpacing: 1.0,
                    color: cs.primary,
                  ),
                ),
                const SizedBox(height: 8),
                Wrap(
                  spacing: 8,
                  runSpacing: 8,
                  children: [
                    ActionChip(
                      backgroundColor: cs.primaryContainer,
                      side: BorderSide.none,
                      avatar: Icon(Icons.home_rounded, size: 18, color: cs.onPrimaryContainer),
                      label: Text(
                        widget.l10n.t('scene.home'),
                        style: TextStyle(fontWeight: FontWeight.w800, color: cs.onPrimaryContainer),
                      ),
                      onPressed: () {
                        Navigator.pop(ctx);
                        unawaited(_activateScene('home'));
                      },
                    ),
                    ActionChip(
                      backgroundColor: cs.secondaryContainer,
                      side: BorderSide.none,
                      avatar: Icon(Icons.movie_rounded, size: 18, color: cs.onSecondaryContainer),
                      label: Text(
                        widget.l10n.t('scene.movie'),
                        style: TextStyle(fontWeight: FontWeight.w800, color: cs.onSecondaryContainer),
                      ),
                      onPressed: () {
                        Navigator.pop(ctx);
                        unawaited(_activateScene('movie'));
                      },
                    ),
                  ],
                ),
                const SizedBox(height: 12),
                SwitchListTile.adaptive(
                  contentPadding: EdgeInsets.zero,
                  title: Text(
                    widget.l10n.t('wifi.trusted_only'),
                    style: TextStyle(fontWeight: FontWeight.w800, color: cs.onSurface),
                  ),
                  subtitle: Text(
                    _currentSsid.isEmpty
                        ? (_networkAllowed ? 'Any Wi-Fi active' : 'Paused — grant location/SSID or disable filter')
                        : 'Current Wi-Fi: $_currentSsid (${_networkAllowed ? "Trusted" : "Paused"})',
                    style: TextStyle(fontSize: 12, color: cs.onSurfaceVariant),
                  ),
                  value: _trustedWifiOnly,
                  onChanged: (val) async {
                    final next = await widget.platformBridge.setTrustedWifiOnly(val);
                    if (next != null && mounted) {
                      setState(() {
                        _trustedWifiOnly = next['trustedWifiOnly'] == true;
                        _trustedSsids = (next['trustedSsids'] as List?)?.cast<String>() ?? const [];
                        _currentSsid = (next['currentSsid'] as String?) ?? '';
                        _networkAllowed = next['networkAllowed'] != false;
                      });
                      setSheetState(() {});
                    }
                  },
                ),
                Wrap(
                  spacing: 6,
                  runSpacing: 6,
                  children: [
                    if (_currentSsid.isNotEmpty && !_trustedSsids.contains(_currentSsid))
                      ActionChip(
                        backgroundColor: cs.tertiaryContainer,
                        side: BorderSide.none,
                        label: Text(
                          '${widget.l10n.t('wifi.trust_current')} ($_currentSsid)',
                          style: TextStyle(color: cs.onTertiaryContainer, fontWeight: FontWeight.w700),
                        ),
                        onPressed: () async {
                          final next = await widget.platformBridge.addTrustedWifiSsid(_currentSsid);
                          if (next != null && mounted) {
                            setState(() {
                              _trustedSsids = (next['trustedSsids'] as List?)?.cast<String>() ?? const [];
                              _networkAllowed = next['networkAllowed'] != false;
                            });
                            setSheetState(() {});
                          }
                        },
                      ),
                    ..._trustedSsids.map((ssid) => InputChip(
                          label: Text(ssid),
                          onDeleted: () async {
                            final next = await widget.platformBridge.removeTrustedWifiSsid(ssid);
                            if (next != null && mounted) {
                              setState(() {
                                _trustedSsids = (next['trustedSsids'] as List?)?.cast<String>() ?? const [];
                                _networkAllowed = next['networkAllowed'] != false;
                              });
                              setSheetState(() {});
                            }
                          },
                        )),
                  ],
                ),
                const SizedBox(height: 10),
                Row(
                  children: [
                    Text(
                      '${widget.l10n.t('lang.title')}: ',
                      style: TextStyle(fontWeight: FontWeight.w800, color: cs.onSurface),
                    ),
                    const SizedBox(width: 8),
                    for (final loc in AppLocale.values) ...[
                      ChoiceChip(
                        label: Text(EcosystemL10n(loc).code.toUpperCase()),
                        selected: widget.l10n.locale == loc,
                        onSelected: (_) {
                          widget.onChangeLocale?.call(loc);
                          Navigator.pop(ctx);
                        },
                      ),
                      const SizedBox(width: 6),
                    ],
                  ],
                ),
                const SizedBox(height: 10),
                Container(
                  decoration: BoxDecoration(
                    color: cs.cardSurface,
                    borderRadius: BorderRadius.circular(22),
                    border: Border.all(color: cs.cardBorder),
                  ),
                  child: SwitchListTile.adaptive(
                    contentPadding:
                        const EdgeInsets.symmetric(horizontal: 14, vertical: 2),
                    title: Text(
                      'Universal Control (Wi-Fi Cursor)',
                      style: TextStyle(
                        fontWeight: FontWeight.w800,
                        color: cs.onSurface,
                      ),
                    ),
                    subtitle: Text(
                      _universalControlOptIn
                          ? (_accessibilityEnabled
                              ? 'Active — turn off to invoke disableSelf() for banking app RASP safety.'
                              : 'Opt-in enabled — enable in Android Accessibility settings when needed.')
                          : 'Opt-in cursor injection. Turning off calls disableSelf() for banking app (RASP) safety.',
                      style: TextStyle(
                        fontSize: 12,
                        color: cs.onSurfaceVariant,
                      ),
                    ),
                    value: _universalControlOptIn,
                    onChanged: (val) async {
                      if (!val) {
                        await widget.platformBridge
                            .setUniversalControlEnabled(false);
                        await widget.platformBridge
                            .disableAccessibilityService();
                        if (mounted) {
                          setState(() {
                            _universalControlOptIn = false;
                            _accessibilityEnabled = false;
                          });
                          setSheetState(() {});
                          _showToast(
                            'Universal Control disabled — Accessibility service deregistered',
                          );
                        }
                      } else {
                        await widget.platformBridge
                            .setUniversalControlEnabled(true);
                        final accEnabled = await widget.platformBridge
                            .isAccessibilityEnabled();
                        if (mounted) {
                          setState(() {
                            _universalControlOptIn = true;
                            _accessibilityEnabled = accEnabled;
                          });
                          setSheetState(() {});
                        }
                        if (!accEnabled) {
                          await widget.platformBridge
                              .openAccessibilitySettings();
                        }
                      }
                    },
                  ),
                ),
                const SizedBox(height: 16),
              _peerTile(
                icon: Icons.computer_rounded,
                title: _pcPeer?.name ?? 'Linux PC',
                subtitle: _pcAuthenticated
                    ? 'Encrypted link active (${_pcPeer?.host})'
                    : (_pcConnected
                        ? 'Connected — pairing needed'
                        : (_pcPeer != null
                            ? 'Standby (${_pcPeer?.host})'
                            : 'Not linked yet')),
                active: _pcAuthenticated,
                accentBg: cs.primaryContainer,
                accentFg: cs.onPrimaryContainer,
                onTap: _pcPeer != null
                    ? () {
                        Navigator.pop(ctx);
                        _connectAndPair(_pcPeer!);
                      }
                    : null,
              ),
              const SizedBox(height: 10),
              _peerTile(
                icon: Icons.tv_rounded,
                title: _tvPeer?.name ?? 'Android TV',
                subtitle: _tvAuthenticated
                    ? 'Direct encrypted P2P (${_tvPeer?.host})'
                    : (_tvConnected
                        ? 'Connected — pairing needed'
                        : (_tvPeer != null
                            ? 'Standby (${_tvPeer?.host})'
                            : 'Waiting for TV on Wi-Fi')),
                active: _tvAuthenticated,
                accentBg: cs.secondaryContainer,
                accentFg: cs.onSecondaryContainer,
                onTap: _tvPeer != null
                    ? () {
                        Navigator.pop(ctx);
                        _connectAndPair(_tvPeer!);
                      }
                    : null,
              ),
              if (_peers.isNotEmpty) ...[
                const SizedBox(height: 16),
                Text(
                  'DISCOVERED ON WI-FI',
                  style: TextStyle(
                    fontSize: 11,
                    fontWeight: FontWeight.w800,
                    letterSpacing: 1.0,
                    color: cs.primary,
                  ),
                ),
                const SizedBox(height: 8),
                ..._peers.map((peer) => Padding(
                      padding: const EdgeInsets.only(bottom: 6),
                      child: Material(
                        color: cs.cardSurface,
                        shape: RoundedRectangleBorder(
                          borderRadius: BorderRadius.circular(22),
                          side: BorderSide(color: cs.cardBorder),
                        ),
                        child: ListTile(
                          shape: RoundedRectangleBorder(
                            borderRadius: BorderRadius.circular(22),
                          ),
                          leading: Icon(
                            peer.deviceType == 'tv'
                                ? Icons.tv_rounded
                                : Icons.computer_rounded,
                            color: cs.primary,
                          ),
                          title: Text(
                            peer.name,
                            style: TextStyle(
                              fontWeight: FontWeight.w800,
                              color: cs.onSurface,
                            ),
                          ),
                          subtitle: Text(
                            '${peer.host}:${peer.port}',
                            style: TextStyle(color: cs.onSurfaceVariant),
                          ),
                          trailing: Icon(
                            Icons.chevron_right_rounded,
                            color: cs.primary,
                          ),
                          onTap: () async {
                            Navigator.pop(ctx);
                            await _connectAndPair(peer);
                          },
                        ),
                      ),
                    )),
              ],
              const SizedBox(height: 14),
              Wrap(
                spacing: 8,
                runSpacing: 8,
                children: [
                  ActionChip(
                    backgroundColor: cs.primaryContainer,
                    side: BorderSide.none,
                    avatar: Icon(
                      _notifAccessEnabled
                          ? Icons.notifications_active_rounded
                          : Icons.notifications_none_rounded,
                      size: 18,
                      color: cs.onPrimaryContainer,
                    ),
                    label: Text(
                      _notifAccessEnabled
                          ? 'Notifications On'
                          : 'Enable Notifications',
                      style: TextStyle(
                        fontWeight: FontWeight.w700,
                        color: cs.onPrimaryContainer,
                      ),
                    ),
                    onPressed: () {
                      Navigator.pop(ctx);
                      widget.platformBridge.openNotificationListenerSettings();
                    },
                  ),
                  ActionChip(
                    backgroundColor: cs.elevatedControl,
                    side: BorderSide(color: cs.cardBorder),
                    avatar: Icon(
                      Icons.bolt_rounded,
                      size: 18,
                      color: cs.primary,
                    ),
                    label: Text(
                      'Keep Alive',
                      style: TextStyle(
                        fontWeight: FontWeight.w700,
                        color: cs.onSurface,
                      ),
                    ),
                    onPressed: () {
                      Navigator.pop(ctx);
                      widget.platformBridge.requestIgnoreBatteryOptimizations();
                    },
                  ),
                  ActionChip(
                    backgroundColor: cs.secondaryContainer,
                    side: BorderSide.none,
                    avatar: Icon(
                      _cameraStreaming
                          ? Icons.videocam_rounded
                          : Icons.videocam_outlined,
                      size: 18,
                      color: cs.onSecondaryContainer,
                    ),
                    label: Text(
                      _cameraStreaming ? 'Stop Webcam' : 'Continuity Camera',
                      style: TextStyle(
                        fontWeight: FontWeight.w700,
                        color: cs.onSecondaryContainer,
                      ),
                    ),
                    onPressed: () async {
                      Navigator.pop(ctx);
                      if (_cameraStreaming) {
                        await widget.platformBridge.stopContinuityCamera();
                        setState(() => _cameraStreaming = false);
                        _showToast('Continuity Camera stopped');
                      } else {
                        final ok =
                            await widget.platformBridge.startContinuityCamera();
                        if (ok) {
                          setState(() => _cameraStreaming = true);
                          _showToast('Streaming camera to PC webcam');
                        } else {
                          _showToast('Grant Camera permission & tap again');
                        }
                      }
                    },
                  ),
                  if (_cameraStreaming)
                    ActionChip(
                      backgroundColor: cs.elevatedControl,
                      side: BorderSide(color: cs.cardBorder),
                      avatar: Icon(
                        Icons.cameraswitch_rounded,
                        size: 18,
                        color: cs.primary,
                      ),
                      label: Text(
                        'Flip Lens',
                        style: TextStyle(
                          fontWeight: FontWeight.w700,
                          color: cs.onSurface,
                        ),
                      ),
                      onPressed: () {
                        Navigator.pop(ctx);
                        widget.platformBridge.switchCameraLens();
                      },
                    ),
                  ActionChip(
                    backgroundColor: cs.tertiaryContainer,
                    side: BorderSide.none,
                    avatar: Icon(
                      _micStreaming ? Icons.mic_rounded : Icons.mic_none_rounded,
                      size: 18,
                      color: cs.onTertiaryContainer,
                    ),
                    label: Text(
                      _micStreaming ? 'Stop Mic' : 'Continuity Mic',
                      style: TextStyle(
                        fontWeight: FontWeight.w700,
                        color: cs.onTertiaryContainer,
                      ),
                    ),
                    onPressed: () async {
                      Navigator.pop(ctx);
                      if (_micStreaming) {
                        await widget.platformBridge.stopContinuityMic();
                        setState(() => _micStreaming = false);
                        _showToast('Continuity Mic stopped');
                      } else {
                        final ok =
                            await widget.platformBridge.startContinuityMic();
                        if (ok) {
                          setState(() => _micStreaming = true);
                          _showToast('Streaming mic to PC (Ecosystem_Mic)');
                        } else {
                          _showToast('Grant Microphone permission & tap again');
                        }
                      }
                    },
                  ),
                  ActionChip(
                    backgroundColor: cs.primaryContainer,
                    side: BorderSide.none,
                    avatar: Icon(
                      _audioReceiving
                          ? Icons.headphones_rounded
                          : Icons.headphones_outlined,
                      size: 18,
                      color: cs.onPrimaryContainer,
                    ),
                    label: Text(
                      _audioReceiving ? 'Stop PC Audio' : 'PC Audio Sink',
                      style: TextStyle(
                        fontWeight: FontWeight.w700,
                        color: cs.onPrimaryContainer,
                      ),
                    ),
                    onPressed: () async {
                      Navigator.pop(ctx);
                      if (_audioReceiving) {
                        await widget.platformBridge.stopAudioReceive();
                        setState(() => _audioReceiving = false);
                        _showToast('PC audio stream stopped');
                      } else {
                        final ok =
                            await widget.platformBridge.startAudioReceive();
                        if (ok) {
                          setState(() => _audioReceiving = true);
                          _showToast('Receiving encrypted PC audio');
                        } else {
                          _showToast('Connect to PC first');
                        }
                      }
                    },
                  ),
                  if (_pcAuthenticated && _pcPeer != null)
                    ActionChip(
                      backgroundColor: cs.secondaryContainer,
                      side: BorderSide.none,
                      avatar: Icon(
                        Icons.desktop_windows_rounded,
                        size: 18,
                        color: cs.onSecondaryContainer,
                      ),
                      label: Text(
                        'Sidecar Display',
                        style: TextStyle(
                          fontWeight: FontWeight.w700,
                          color: cs.onSecondaryContainer,
                        ),
                      ),
                      onPressed: () {
                        Navigator.pop(ctx);
                        Navigator.of(context).push(
                          MaterialPageRoute(
                            builder: (_) => SidecarScreen(
                              deviceId: _deviceId,
                              pcPeer: _pcPeer!,
                              pairing: _pairing,
                              controlWs: _pcWs,
                              platformBridge: widget.platformBridge,
                            ),
                          ),
                        );
                      },
                    ),
                  if (_pcAuthenticated)
                    ActionChip(
                      backgroundColor: cs.primaryContainer,
                      side: BorderSide.none,
                      avatar: Icon(
                        Icons.photo_camera_rounded,
                        size: 18,
                        color: cs.onPrimaryContainer,
                      ),
                      label: Text(
                        'Snap Photo → PC',
                        style: TextStyle(
                          fontWeight: FontWeight.w700,
                          color: cs.onPrimaryContainer,
                        ),
                      ),
                      onPressed: () async {
                        Navigator.pop(ctx);
                        final ok = await widget.platformBridge.capturePhotoToPc(
                          mode: 'photo',
                        );
                        if (ok) await HapticFeedback.lightImpact();
                        _showToast(
                          ok
                              ? 'Sent ✓ Photo copied to PC clipboard & Downloads'
                              : 'Grant Camera permission & try again',
                        );
                      },
                    ),
                  if (_pcAuthenticated)
                    ActionChip(
                      backgroundColor: cs.secondaryContainer,
                      side: BorderSide.none,
                      avatar: Icon(
                        Icons.document_scanner_rounded,
                        size: 18,
                        color: cs.onSecondaryContainer,
                      ),
                      label: Text(
                        'Scan Doc → PC',
                        style: TextStyle(
                          fontWeight: FontWeight.w700,
                          color: cs.onSecondaryContainer,
                        ),
                      ),
                      onPressed: () async {
                        Navigator.pop(ctx);
                        final ok = await widget.platformBridge.capturePhotoToPc(
                          mode: 'document',
                        );
                        if (ok) await HapticFeedback.lightImpact();
                        _showToast(
                          ok
                              ? 'Sent ✓ Scanned doc copied to PC clipboard & Downloads'
                              : 'Grant Camera permission & try again',
                        );
                      },
                    ),
                  ActionChip(
                    backgroundColor: cs.tertiaryContainer,
                    side: BorderSide.none,
                    avatar: Icon(
                      _phoneStateGranted
                          ? Icons.phone_in_talk_rounded
                          : Icons.phone_disabled_rounded,
                      size: 18,
                      color: cs.onTertiaryContainer,
                    ),
                    label: Text(
                      _phoneStateGranted
                          ? 'Call Auto-Pause On'
                          : 'Call Auto-Pause',
                      style: TextStyle(
                        fontWeight: FontWeight.w700,
                        color: cs.onTertiaryContainer,
                      ),
                    ),
                    onPressed: () async {
                      final ok = await widget.platformBridge
                          .requestPhoneStatePermission();
                      if (mounted) {
                        setState(() => _phoneStateGranted = ok);
                        setSheetState(() {});
                        _showToast(
                          ok
                              ? 'Call Auto-Pause enabled for active PC/TV media'
                              : 'Grant Phone permission to auto-pause on incoming calls',
                        );
                      }
                    },
                  ),
                  ActionChip(
                    backgroundColor: cs.elevatedControl,
                    side: BorderSide(color: cs.cardBorder),
                    avatar: Icon(
                      Icons.tv_rounded,
                      size: 18,
                      color: cs.primary,
                    ),
                    label: Text(
                      'TV Receiver Mode',
                      style: TextStyle(
                        fontWeight: FontWeight.w700,
                        color: cs.onSurface,
                      ),
                    ),
                    onPressed: () {
                      Navigator.pop(ctx);
                      widget.onSwitchToTv();
                    },
                  ),
                ],
              ),
            ],
          ),
        ),
      );
        },
      ),
    );
  }

  Widget _peerTile({
    required IconData icon,
    required String title,
    required String subtitle,
    required bool active,
    required Color accentBg,
    required Color accentFg,
    VoidCallback? onTap,
  }) {
    final cs = Theme.of(context).colorScheme;
    return Material(
      color: cs.cardSurface,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(24),
        side: BorderSide(color: cs.cardBorder),
      ),
      child: ListTile(
        contentPadding: const EdgeInsets.symmetric(horizontal: 14, vertical: 4),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(24)),
        leading: Container(
          width: 44,
          height: 44,
          decoration: BoxDecoration(
            color: active ? accentBg : cs.surfaceContainerLow,
            borderRadius: BorderRadius.circular(16),
          ),
          child: Icon(
            icon,
            color: active ? accentFg : cs.onSurfaceVariant,
          ),
        ),
        title: Text(
          title,
          style: TextStyle(
            fontWeight: FontWeight.w800,
            color: cs.onSurface,
          ),
        ),
        subtitle: Text(
          subtitle,
          style: TextStyle(
            fontSize: 12,
            fontWeight: FontWeight.w600,
            color: cs.onSurfaceVariant,
          ),
        ),
        trailing: Icon(
          active
              ? Icons.verified_user_rounded
              : Icons.radio_button_unchecked_rounded,
          color: active ? accentFg : cs.outline,
        ),
        onTap: onTap,
      ),
    );
  }

  String _headerTitle() {
    if (_tabIndex == 2) return widget.l10n.t('files.title');
    if (_tabIndex == 1) return _tvPeer?.name ?? 'Android TV';
    return _pcPeer?.name ?? 'Linux PC';
  }

  bool _isShieldActive() {
    if (_tabIndex == 1) return _tvAuthenticated || _pcAuthenticated;
    if (_tabIndex == 2) return _pcAuthenticated || _tvAuthenticated;
    return _pcAuthenticated;
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _themeSyncSub?.cancel();
    _nativeControlSub?.cancel();
    _peersSub?.cancel();
    _pcConnSub?.cancel();
    _tvConnSub?.cancel();
    _pcInSub?.cancel();
    _tvInSub?.cancel();
    _sharedFilesSub?.cancel();
    _sharedTextSub?.cancel();
    _launchActionSub?.cancel();
    _voiceEventSub?.cancel();
    _transferService?.dispose();
    _discovery.dispose();
    _deskAppsCtrl.close();
    _deskCaptureCtrl.close();
    _pcWs.dispose();
    _tvWs.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final tvRemoteSocket = _tvAuthenticated ? _tvWs : _pcWs;
    final shieldActive = _isShieldActive();

    final screenSize = MediaQuery.of(context).size;

    final pcOnline = _pcAuthenticated || _nativePcConnected;
    final tvOnline = _tvAuthenticated || _nativeTvConnected;
    final anyConnected = pcOnline || tvOnline;
    final homeDevices = [
      HomeDevicePill(
        id: 'pc',
        label: _pcPeer?.name ?? 'CachyOS',
        connected: pcOnline,
      ),
      const HomeDevicePill(
        id: 'phone',
        label: 'Pixel 9',
        connected: true,
      ),
      HomeDevicePill(
        id: 'tv',
        label: _tvPeer?.name ?? 'Smart TV',
        connected: tvOnline,
      ),
    ];
    final activeHomeMedia = _activeTarget == 'tv'
        ? _tvMedia
        : (_activeTarget == 'pc' ? _pcMedia : null);
    final activeHomeOnline = _activeTarget == 'phone'
        ? true
        : (_activeTarget == 'tv' ? (tvOnline || pcOnline) : pcOnline);

    final isDark = Theme.of(context).brightness == Brightness.dark;
    return Scaffold(
      body: Stack(
        children: [
          Container(
            decoration: BoxDecoration(
              gradient: LinearGradient(
                begin: Alignment.topCenter,
                end: Alignment.bottomCenter,
                colors: [
                  Color.alphaBlend(
                    cs.primary.withValues(alpha: isDark ? 0.08 : 0.10),
                    cs.surface,
                  ),
                  cs.surface,
                ],
                stops: const [0.0, 0.35],
              ),
            ),
            child: SafeArea(
              bottom: !_homeSheetMode,
              child: _homeSheetMode
                  ? Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        Padding(
                          padding: const EdgeInsets.fromLTRB(20, 12, 12, 8),
                          child: Row(
                            mainAxisAlignment: MainAxisAlignment.spaceBetween,
                            children: [
                              Row(
                                mainAxisSize: MainAxisSize.min,
                                children: [
                                  EcosystemStatusDot(connected: anyConnected, size: 10),
                                  const SizedBox(width: 10),
                                  Text(
                                    'Ecosystem',
                                    style: TextStyle(
                                      fontSize: 22,
                                      fontWeight: FontWeight.w900,
                                      letterSpacing: -0.6,
                                      color: cs.onSurface,
                                    ),
                                  ),
                                ],
                              ),
                              IconButton(
                                tooltip: 'Network & Security',
                                onPressed: _openEcosystemSheet,
                                icon: Icon(
                                  shieldActive
                                      ? Icons.shield_outlined
                                      : Icons.tune_rounded,
                                  color: cs.onSurfaceVariant,
                                ),
                              ),
                            ],
                          ),
                        ),
                        const Spacer(),
                        if (_voiceStatus == 'listening') ...[
                          Padding(
                            padding: const EdgeInsets.fromLTRB(16, 0, 16, 10),
                            child: Container(
                              padding: const EdgeInsets.symmetric(
                                  horizontal: 14, vertical: 10),
                              decoration: BoxDecoration(
                                color: cs.inverseSurface,
                                borderRadius: BorderRadius.circular(20),
                              ),
                              child: Row(
                                children: [
                                  Icon(Icons.mic_rounded,
                                      color: cs.primaryContainer, size: 18),
                                  const SizedBox(width: 8),
                                  Expanded(
                                    child: Text(
                                      _voicePartial.isNotEmpty
                                          ? _voicePartial
                                          : 'Listening for TV Voice Search…',
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                      style: TextStyle(
                                        fontSize: 12,
                                        fontWeight: FontWeight.w700,
                                        color: cs.onInverseSurface,
                                      ),
                                    ),
                                  ),
                                  TextButton(
                                    onPressed: () {
                                      _voiceSessionId = null;
                                      setState(() => _voiceStatus = 'idle');
                                      unawaited(widget.platformBridge
                                          .stopTvVoiceListening());
                                    },
                                    child: Text(
                                      'Stop',
                                      style: TextStyle(color: cs.primaryContainer),
                                    ),
                                  ),
                                ],
                              ),
                            ),
                          ),
                        ],
                        OneHandedHomeSheet(
                          devices: homeDevices,
                          activeTarget: _activeTarget,
                          onSelectTarget: (id) {
                            setState(() => _activeTarget = id);
                          },
                          activeMedia: activeHomeMedia,
                          activeOnline: activeHomeOnline,
                          onMediaControl: _controlActiveMedia,
                          recentClipboard: _recentClipboard.items,
                          onCopyClip: _copyRecentClipboardItem,
                          onSendClip: _sendRecentClipboardItem,
                          onPushCurrentClipboard: _sendPhoneClipboard,
                          onOpenTouchpad: () {
                            setState(() {
                              _homeSheetMode = false;
                              _selectTab(0);
                            });
                          },
                          onOpenRemote: () {
                            setState(() {
                              _homeSheetMode = false;
                              _selectTab(1);
                            });
                          },
                          onOpenFiles: () {
                            setState(() {
                              _homeSheetMode = false;
                              _selectTab(2);
                            });
                          },
                          onOpenDesk: () {
                            Navigator.of(context).push(
                              MaterialPageRoute(
                                builder: (_) => DeskCompanionScreen(
                                  deviceId: _deviceId,
                                  pcWs: _pcWs,
                                  pcConnected: pcOnline,
                                  pcMedia: _pcMedia,
                                  onControlPcMedia: _sendMediaControl,
                                  onSendMessage: (msg, {required String target}) =>
                                      _sendRemoteMessage(msg, target: target),
                                  appsStream: _deskAppsCtrl.stream,
                                  captureResultStream: _deskCaptureCtrl.stream,
                                  initialApps: _deskApps,
                                  initialRecording: _deskRecording,
                                ),
                              ),
                            );
                          },
                        ),
                      ],
                    )
                  : Padding(
                padding: const EdgeInsets.fromLTRB(20, 14, 20, 14),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    // Sub-view Header with Back to Home Sheet
                    Row(
                      children: [
                        IconButton(
                          tooltip: 'Home',
                          onPressed: () {
                            HapticFeedback.selectionClick();
                            setState(() => _homeSheetMode = true);
                          },
                          icon: const Icon(Icons.arrow_back_rounded),
                        ),
                        Expanded(
                          child: Text(
                            _headerTitle(),
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(
                              fontSize: 24,
                              fontWeight: FontWeight.w900,
                              letterSpacing: -0.6,
                              color: cs.onSurface,
                            ),
                          ),
                        ),
                        EcosystemStatusDot(connected: anyConnected, size: 9),
                        IconButton(
                          tooltip: 'Network & Security',
                          onPressed: _openEcosystemSheet,
                          icon: Icon(
                            shieldActive
                                ? Icons.shield_outlined
                                : Icons.tune_rounded,
                            color: cs.primary,
                          ),
                        ),
                      ],
                    ),

                    const SizedBox(height: 12),

                    // Controls Row: Asymmetric PC | TV Connected Group
                    Row(
                      mainAxisAlignment: MainAxisAlignment.spaceBetween,
                      children: [
                        Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            _segmentButton(
                              label: widget.l10n.t('tab.pc'),
                              selected: _tabIndex == 0,
                              borderRadius: const BorderRadius.only(
                                topLeft: Radius.circular(26),
                                bottomLeft: Radius.circular(26),
                                topRight: Radius.circular(10),
                                bottomRight: Radius.circular(10),
                              ),
                              onTap: () {
                                HapticFeedback.selectionClick();
                                _selectTab(0);
                              },
                            ),
                            const SizedBox(width: 4),
                            _segmentButton(
                              label: widget.l10n.t('tab.tv'),
                              selected: _tabIndex == 1,
                              borderRadius: const BorderRadius.only(
                                topLeft: Radius.circular(10),
                                bottomLeft: Radius.circular(10),
                                topRight: Radius.circular(26),
                                bottomRight: Radius.circular(26),
                              ),
                              onTap: () {
                                HapticFeedback.selectionClick();
                                _selectTab(1);
                              },
                            ),
                          ],
                        ),
                        TextButton.icon(
                          onPressed: () {
                            HapticFeedback.selectionClick();
                            _selectTab(2);
                          },
                          icon: const Icon(Icons.folder_outlined, size: 18),
                          label: Text(widget.l10n.t('dock.files')),
                        ),
                      ],
                    ),

                    const SizedBox(height: 12),

                    if (_tabIndex == 0 &&
                        !_touchpadNowPlayingAtBottom &&
                        _activeTouchpadMedia != null) ...[
                      _nowPlayingBar(
                        cs,
                        _activeTouchpadMedia!.$2,
                        _activeTouchpadMedia!.$1,
                      ),
                      const SizedBox(height: 12),
                    ],

                    if (_voiceStatus == 'listening') ...[
                      Container(
                        padding: const EdgeInsets.symmetric(
                            horizontal: 14, vertical: 10),
                        decoration: BoxDecoration(
                          color: cs.inverseSurface,
                          borderRadius: BorderRadius.circular(20),
                        ),
                        child: Row(
                          children: [
                            Icon(Icons.mic_rounded,
                                color: cs.primaryContainer, size: 18),
                            const SizedBox(width: 8),
                            Expanded(
                              child: Text(
                                _voicePartial.isNotEmpty
                                    ? _voicePartial
                                    : 'Listening with Phone mic for TV Voice Search...',
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                  fontSize: 12,
                                  fontWeight: FontWeight.w700,
                                  color: cs.onInverseSurface,
                                ),
                              ),
                            ),
                            TextButton(
                              onPressed: () {
                                _voiceSessionId = null;
                                setState(() => _voiceStatus = 'idle');
                                unawaited(
                                    widget.platformBridge.stopTvVoiceListening());
                              },
                              child: Text(
                                'Stop',
                                style: TextStyle(color: cs.primaryContainer),
                              ),
                            ),
                          ],
                        ),
                      ),
                      const SizedBox(height: 10),
                    ],

                    // Main Content Viewport
                    Expanded(
                      child: IndexedStack(
                        index: _tabIndex,
                        children: [
                          TouchpadScreen(
                            deviceId: _deviceId,
                            wsClient: _pcWs,
                            tvWsClient: tvRemoteSocket,
                            pcConnected: _pcAuthenticated || _nativePcConnected,
                            tvConnected: _tvAuthenticated ||
                                _pcAuthenticated ||
                                _nativeTvConnected,
                            onSendMessage: (msg, {required String target}) =>
                                _sendRemoteMessage(msg, target: target),
                            showKeyboardBar: _keyboardBarOpen,
                            onCloseKeyboard: () =>
                                setState(() => _keyboardBarOpen = false),
                          ),
                          RemoteScreen(
                            deviceId: _deviceId,
                            wsClient: tvRemoteSocket,
                            tvMedia: _tvMedia,
                            pcMedia: _pcMedia,
                            onControlTvMedia: _sendTvMediaControl,
                            onControlPcMedia: _sendMediaControl,
                            platformBridge: widget.platformBridge,
                            pcConnected: _pcAuthenticated || _nativePcConnected,
                            isTargetConnected: _tvAuthenticated ||
                                _pcAuthenticated ||
                                _nativeTvConnected,
                            onReconnect: () => _forceReconnectTarget('tv'),
                            onSendMessage: (msg, {required String target}) =>
                                _sendRemoteMessage(msg, target: target),
                            onSendPcVoiceMessage: (m) {
                              unawaited(_sendRemoteMessage(m, target: 'pc'));
                            },
                            openVoiceSeq: _openVoiceSeq,
                            showKeyboardBar: _keyboardBarOpen,
                            onOpenKeyboard: () =>
                                setState(() => _keyboardBarOpen = true),
                            onCloseKeyboard: () =>
                                setState(() => _keyboardBarOpen = false),
                          ),
                          FilesScreen(
                            platformBridge: widget.platformBridge,
                            transferService: _transferService,
                            pcPeer: _pcAuthenticated ? _pcPeer : null,
                            tvPeer: _tvAuthenticated ? _tvPeer : null,
                            pcWs: _pcWs,
                            tvWs: _tvWs,
                            pcCaps: _pcCaps,
                            tvCaps: _tvCaps,
                            l10n: widget.l10n,
                          ),
                        ],
                      ),
                    ),

                    if (_tabIndex == 0 &&
                        _touchpadNowPlayingAtBottom &&
                        _activeTouchpadMedia != null) ...[
                      const SizedBox(height: 10),
                      _nowPlayingBar(
                        cs,
                        _activeTouchpadMedia!.$2,
                        _activeTouchpadMedia!.$1,
                      ),
                    ],

                    const SizedBox(height: 14),

                    // Floating Expressive Pill Dock
                    Center(
                      child: Container(
                        padding: const EdgeInsets.all(8),
                        decoration: BoxDecoration(
                          color: cs.dockSurface,
                          borderRadius: BorderRadius.circular(40),
                          border: Border.all(color: cs.cardBorder),
                          boxShadow: [
                            BoxShadow(
                              color: cs.shadow.withValues(alpha: 0.14),
                              blurRadius: 20,
                              offset: const Offset(0, 8),
                            ),
                          ],
                        ),
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            _dockButton(
                              cs: cs,
                              tooltip: widget.l10n.t('dock.keyboard'),
                              icon: Icons.keyboard_alt_outlined,
                              active: _tabIndex == 0 ||
                                  (_tabIndex == 1 && _keyboardBarOpen),
                              onTap: () {
                                HapticFeedback.selectionClick();
                                if (_tabIndex == 0 || _tabIndex == 1) {
                                  setState(() =>
                                      _keyboardBarOpen = !_keyboardBarOpen);
                                } else {
                                  _selectTab(0);
                                  setState(() => _keyboardBarOpen = true);
                                }
                              },
                            ),
                            const SizedBox(width: 6),
                            _dockButton(
                              cs: cs,
                              tooltip: widget.l10n.t('dock.clipboard'),
                              icon: Icons.content_paste_go_rounded,
                              active: false,
                              onTap: _sendPhoneClipboard,
                            ),
                            const SizedBox(width: 6),
                            _dockButton(
                              cs: cs,
                              tooltip: widget.l10n.t('dock.remote'),
                              icon: Icons.tv_rounded,
                              active: _tabIndex == 1,
                              onTap: () {
                                HapticFeedback.selectionClick();
                                _selectTab(1);
                              },
                            ),
                            const SizedBox(width: 6),
                            _dockButton(
                              cs: cs,
                              tooltip: widget.l10n.t('dock.files'),
                              icon: Icons.folder_outlined,
                              active: _tabIndex == 2,
                              onTap: () {
                                HapticFeedback.selectionClick();
                                _selectTab(2);
                              },
                            ),
                            const SizedBox(width: 6),
                            _dockButton(
                              cs: cs,
                              tooltip: 'Desk Companion',
                              icon: Icons.dashboard_customize_rounded,
                              active: false,
                              onTap: () {
                                HapticFeedback.selectionClick();
                                Navigator.of(context).push(
                                  MaterialPageRoute(
                                    builder: (_) => DeskCompanionScreen(
                                      deviceId: _deviceId,
                                      pcWs: _pcWs,
                                      pcConnected: _pcAuthenticated || _nativePcConnected,
                                      pcMedia: _pcMedia,
                                      onControlPcMedia: _sendMediaControl,
                                      onSendMessage: (msg, {required String target}) =>
                                          _sendRemoteMessage(msg, target: target),
                                      appsStream: _deskAppsCtrl.stream,
                                      captureResultStream: _deskCaptureCtrl.stream,
                                      initialApps: _deskApps,
                                      initialRecording: _deskRecording,
                                    ),
                                  ),
                                );
                              },
                            ),
                          ],
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
          if (_findRinging)
            Positioned(
              top: MediaQuery.of(context).padding.top + 12,
              left: 16,
              right: 16,
              child: Material(
                elevation: 10,
                borderRadius: BorderRadius.circular(24),
                color: cs.primary,
                child: Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 18, vertical: 14),
                  child: Row(
                    children: [
                      Icon(Icons.notifications_active_rounded,
                          color: cs.onPrimary, size: 28),
                      const SizedBox(width: 12),
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            Text(
                              'Find My Phone',
                              style: TextStyle(
                                color: cs.onPrimary,
                                fontWeight: FontWeight.w900,
                                fontSize: 16,
                              ),
                            ),
                            Text(
                              _findMessage,
                              style: TextStyle(
                                color: cs.onPrimary.withValues(alpha: 0.85),
                                fontSize: 12,
                              ),
                            ),
                          ],
                        ),
                      ),
                      FilledButton(
                        style: FilledButton.styleFrom(
                          backgroundColor: cs.surfaceContainerLowest,
                          foregroundColor: cs.onSurface,
                        ),
                        onPressed: () async {
                          await widget.platformBridge.stopFindDeviceAlarm();
                          if (mounted) setState(() => _findRinging = false);
                        },
                        child: const Text('Stop Ringing'),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          if (_ucCursorActive)
            Positioned(
              left: (_ucCursorX * screenSize.width - 14)
                  .clamp(0.0, screenSize.width - 28),
              top: (_ucCursorY * screenSize.height - 14)
                  .clamp(0.0, screenSize.height - 28),
              child: IgnorePointer(
                child: Container(
                  width: 28,
                  height: 28,
                  decoration: BoxDecoration(
                    shape: BoxShape.circle,
                    color: cs.primary.withValues(alpha: 0.85),
                    border: Border.all(color: cs.onPrimary, width: 3),
                    boxShadow: [
                      BoxShadow(
                        color: Colors.black.withValues(alpha: 0.3),
                        blurRadius: 10,
                      ),
                    ],
                  ),
                ),
              ),
            ),
        ],
      ),
    );
  }

  (String, Map<String, dynamic>)? get _activeTouchpadMedia {
    if (_pcAuthenticated &&
        _pcMedia != null &&
        (_pcMedia!['status'] as String?) != 'stopped') {
      return ('pc', _pcMedia!);
    }
    if ((_tvAuthenticated || _pcAuthenticated) &&
        _tvMedia != null &&
        (_tvMedia!['status'] as String?) != 'stopped') {
      return ('tv', _tvMedia!);
    }
    return null;
  }

  void _handleTouchpadNowPlayingSlide({
    double deltaY = 0,
    double velocityY = 0,
  }) {
    final bool isUp =
        deltaY <= -24 || (deltaY <= -8 && velocityY <= -240) || velocityY <= -340;
    final bool isDown =
        deltaY >= 24 || (deltaY >= 8 && velocityY >= 240) || velocityY >= 340;
    if (!isUp && !isDown) {
      if (_touchpadNowPlayingDragOffset != 0) {
        setState(() => _touchpadNowPlayingDragOffset = 0.0);
      }
      return;
    }
    HapticFeedback.selectionClick();
    setState(() {
      _touchpadNowPlayingDragOffset = 0.0;
      if (isUp) {
        if (_touchpadNowPlayingAtBottom && _touchpadNowPlayingCollapsed) {
          _touchpadNowPlayingCollapsed = false;
        } else if (_touchpadNowPlayingAtBottom) {
          _touchpadNowPlayingAtBottom = false;
        } else if (!_touchpadNowPlayingCollapsed) {
          _touchpadNowPlayingCollapsed = true;
        }
      } else {
        if (!_touchpadNowPlayingAtBottom && _touchpadNowPlayingCollapsed) {
          _touchpadNowPlayingCollapsed = false;
        } else if (!_touchpadNowPlayingAtBottom) {
          _touchpadNowPlayingAtBottom = true;
        } else if (!_touchpadNowPlayingCollapsed) {
          _touchpadNowPlayingCollapsed = true;
        }
      }
    });
  }

  Widget _nowPlayingBar(
    ColorScheme cs,
    Map<String, dynamic> media,
    String target,
  ) {
    final title = (media['title'] as String?) ??
        (target == 'tv' ? 'Playing on TV' : 'Playing on PC');
    final artist = (media['artist'] as String?) ?? '';
    final player = (media['player'] as String?) ?? target.toUpperCase();
    final playing = (media['status'] as String?) == 'playing';
    void sendAction(String action) {
      if (target == 'tv') {
        _sendTvMediaControl(action);
      } else {
        _sendMediaControl(action);
      }
    }

    return GestureDetector(
      behavior: HitTestBehavior.translucent,
      onVerticalDragUpdate: (d) {
        setState(() {
          _touchpadNowPlayingDragOffset =
              (_touchpadNowPlayingDragOffset + d.delta.dy).clamp(-42.0, 42.0);
        });
      },
      onVerticalDragEnd: (d) => _handleTouchpadNowPlayingSlide(
        deltaY: _touchpadNowPlayingDragOffset,
        velocityY: d.primaryVelocity ?? 0.0,
      ),
      onVerticalDragCancel: () {
        if (_touchpadNowPlayingDragOffset != 0.0) {
          setState(() => _touchpadNowPlayingDragOffset = 0.0);
        }
      },
      child: Transform.translate(
        offset: Offset(0, _touchpadNowPlayingDragOffset),
        child: Container(
          padding: EdgeInsets.fromLTRB(
            12,
            6,
            8,
            _touchpadNowPlayingCollapsed ? 6 : 10,
          ),
          decoration: BoxDecoration(
            color: cs.mediaCardSurface,
            borderRadius: BorderRadius.circular(24),
            border: Border.all(color: cs.cardBorder),
            boxShadow: [
              BoxShadow(
                color: cs.shadow.withValues(alpha: 0.06),
                blurRadius: 12,
                offset: const Offset(0, 4),
              ),
            ],
          ),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Center(
                child: Container(
                  width: 30,
                  height: 3.5,
                  margin: const EdgeInsets.only(bottom: 5),
                  decoration: BoxDecoration(
                    color: cs.onSurfaceVariant.withValues(alpha: 0.30),
                    borderRadius: BorderRadius.circular(999),
                  ),
                ),
              ),
              Row(
                children: [
                  Container(
                    width: _touchpadNowPlayingCollapsed ? 28 : 36,
                    height: _touchpadNowPlayingCollapsed ? 28 : 36,
                    decoration: BoxDecoration(
                      color: cs.primaryContainer,
                      borderRadius: BorderRadius.circular(12),
                    ),
                    child: Icon(
                      playing
                          ? Icons.graphic_eq_rounded
                          : (target == 'tv'
                              ? Icons.tv_rounded
                              : Icons.music_note_rounded),
                      size: _touchpadNowPlayingCollapsed ? 16 : 19,
                      color: cs.primary,
                    ),
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Text(
                          title,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(
                            fontSize: 13,
                            fontWeight: FontWeight.w800,
                            color: cs.onSurface,
                          ),
                        ),
                        if (!_touchpadNowPlayingCollapsed)
                          Text(
                            '${target.toUpperCase()} · ${artist.isNotEmpty ? '$artist · $player' : player}',
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(
                              fontSize: 11,
                              fontWeight: FontWeight.w600,
                              color: cs.onSurfaceVariant,
                            ),
                          ),
                      ],
                    ),
                  ),
                  if (!_touchpadNowPlayingCollapsed)
                    IconButton(
                      visualDensity: VisualDensity.compact,
                      icon: Icon(Icons.skip_previous_rounded, color: cs.onSurface),
                      onPressed: () => sendAction('previous'),
                    ),
                  IconButton(
                    visualDensity: VisualDensity.compact,
                    icon: Icon(
                      playing
                          ? Icons.pause_circle_filled_rounded
                          : Icons.play_circle_filled_rounded,
                      size: _touchpadNowPlayingCollapsed ? 26 : 30,
                      color: cs.primary,
                    ),
                    onPressed: () => sendAction('play_pause'),
                  ),
                  if (!_touchpadNowPlayingCollapsed)
                    IconButton(
                      visualDensity: VisualDensity.compact,
                      icon: Icon(Icons.skip_next_rounded, color: cs.onSurface),
                      onPressed: () => sendAction('next'),
                    ),
                  IconButton(
                    tooltip: _touchpadNowPlayingAtBottom
                        ? 'Move Now Playing up'
                        : 'Move Now Playing down',
                    visualDensity: VisualDensity.compact,
                    constraints:
                        const BoxConstraints(minWidth: 28, minHeight: 28),
                    padding: EdgeInsets.zero,
                    icon: Icon(
                      _touchpadNowPlayingAtBottom
                          ? Icons.vertical_align_top_rounded
                          : Icons.vertical_align_bottom_rounded,
                      size: 18,
                      color: cs.onSurfaceVariant,
                    ),
                    onPressed: () {
                      HapticFeedback.selectionClick();
                      setState(() {
                        _touchpadNowPlayingAtBottom =
                            !_touchpadNowPlayingAtBottom;
                        _touchpadNowPlayingCollapsed = false;
                      });
                    },
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _segmentButton({
    required String label,
    required bool selected,
    required BorderRadius borderRadius,
    required VoidCallback onTap,
  }) {
    final cs = Theme.of(context).colorScheme;
    return AnimatedContainer(
      duration: const Duration(milliseconds: 220),
      curve: Curves.easeOutBack,
      decoration: BoxDecoration(
        color: selected ? cs.primary : cs.elevatedControl,
        borderRadius: borderRadius,
        border: selected ? null : Border.all(color: cs.cardBorder),
      ),
      child: Material(
        color: Colors.transparent,
        borderRadius: borderRadius,
        child: InkWell(
          borderRadius: borderRadius,
          onTap: onTap,
          child: SizedBox(
            height: 52,
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 28),
              child: Center(
                child: Text(
                  label,
                  style: TextStyle(
                    fontSize: 16,
                    fontWeight: FontWeight.w800,
                    color: selected ? cs.onPrimary : cs.onSurface,
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _dockButton({
    required ColorScheme cs,
    required String tooltip,
    required IconData icon,
    required bool active,
    required VoidCallback onTap,
  }) {
    return Tooltip(
      message: tooltip,
      child: AnimatedContainer(
        duration: const Duration(milliseconds: 220),
        curve: Curves.easeOutBack,
        width: 60,
        height: 56,
        decoration: BoxDecoration(
          color: active ? cs.primary : Colors.transparent,
          borderRadius: BorderRadius.circular(28),
        ),
        child: Material(
          color: Colors.transparent,
          borderRadius: BorderRadius.circular(28),
          child: InkWell(
            borderRadius: BorderRadius.circular(28),
            onTap: onTap,
            child: Icon(
              icon,
              size: 26,
              color: active ? cs.onPrimary : cs.onSurfaceVariant,
            ),
          ),
        ),
      ),
    );
  }
}
