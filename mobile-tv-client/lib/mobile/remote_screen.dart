import 'dart:async';
import 'dart:convert';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import '../core/clipboard_bridge.dart';
import '../core/protocol.dart';
import '../core/theme_manager.dart';
import '../core/ws_client.dart';

class _AppShortcut {
  final String name;
  final String packageName;
  final int bgValue;
  final int fgValue;

  const _AppShortcut({
    required this.name,
    required this.packageName,
    required this.bgValue,
    required this.fgValue,
  });

  Map<String, dynamic> toJson() => {
        'name': name,
        'packageName': packageName,
        'bgValue': bgValue,
        'fgValue': fgValue,
      };

  factory _AppShortcut.fromJson(Map<String, dynamic> json) => _AppShortcut(
        name: json['name'] as String,
        packageName: json['packageName'] as String,
        bgValue: (json['bgValue'] as num?)?.toInt() ?? 0xFFFFDBD0,
        fgValue: (json['fgValue'] as num?)?.toInt() ?? 0xFF3A0B00,
      );
}

/// Material 3 Expressive Compact Remote Deck with Symmetrical VOL / CH Pills and Unified Player Card.
class RemoteScreen extends StatefulWidget {
  final String deviceId;
  final EcosystemWsClient wsClient;
  final Map<String, dynamic>? tvMedia;
  final Map<String, dynamic>? pcMedia;
  final void Function(String action, {double? volume, int? positionMs})?
      onControlTvMedia;
  final void Function(String action, {double? volume, int? positionMs})?
      onControlPcMedia;
  final void Function(int direction)? onControlPhoneVolume;
  final PlatformBridge? platformBridge;
  final bool pcConnected;
  final bool isTargetConnected;
  final VoidCallback? onReconnect;
  final Future<bool> Function(EcosystemMessage msg, {required String target})?
      onSendMessage;
  final void Function(EcosystemMessage msg)? onSendPcVoiceMessage;
  final int openVoiceSeq;
  final String? target;
  final bool showKeyboardBar;
  final VoidCallback? onCloseKeyboard;
  final VoidCallback? onOpenKeyboard;
  final VoidCallback? onHandoff;
  final String? handoffTooltip;
  final double bottomPadding;

  const RemoteScreen({
    super.key,
    required this.deviceId,
    required this.wsClient,
    this.tvMedia,
    this.pcMedia,
    this.onControlTvMedia,
    this.onControlPcMedia,
    this.onControlPhoneVolume,
    this.platformBridge,
    this.pcConnected = false,
    this.isTargetConnected = true,
    this.onReconnect,
    this.onSendMessage,
    this.onSendPcVoiceMessage,
    this.openVoiceSeq = 0,
    this.target,
    this.showKeyboardBar = false,
    this.onCloseKeyboard,
    this.onOpenKeyboard,
    this.onHandoff,
    this.handoffTooltip,
    this.bottomPadding = 20.0,
  });

  @override
  State<RemoteScreen> createState() => _RemoteScreenState();
}

class _RemoteScreenState extends State<RemoteScreen> {
  static const _storage = FlutterSecureStorage();
  static const _shortcutsKey = 'ecosystem_tv_app_shortcuts_v3';
  static const _nowPlayingBottomKey = 'ecosystem_now_playing_bottom_v1';
  static const _nowPlayingCollapsedKey = 'ecosystem_now_playing_collapsed_v1';

  static const List<_AppShortcut> _defaultShortcuts = [
    _AppShortcut(
      name: 'YouTube',
      packageName: 'com.google.android.youtube.tv',
      bgValue: 0xFFFFDBD0,
      fgValue: 0xFFA63B1F,
    ),
    _AppShortcut(
      name: 'Netflix',
      packageName: 'com.netflix.ninja',
      bgValue: 0xFF3A0B00,
      fgValue: 0xFFFFDBD0,
    ),
    _AppShortcut(
      name: 'Prime',
      packageName: 'com.amazon.amazonvideo.livingroom',
      bgValue: 0xFFBDF0F1,
      fgValue: 0xFF004F51,
    ),
    _AppShortcut(
      name: 'Shahid',
      packageName: 'net.mbc.shahidTV',
      bgValue: 0xFFD9F2E4,
      fgValue: 0xFF0F4C2E,
    ),
    _AppShortcut(
      name: 'Stremio',
      packageName: 'com.stremio.one',
      bgValue: 0xFFE9E8FF,
      fgValue: 0xFF3F43B0,
    ),
    _AppShortcut(
      name: 'Spotify',
      packageName: 'com.spotify.tv.android',
      bgValue: 0xFFD7F5DD,
      fgValue: 0xFF105426,
    ),
    _AppShortcut(
      name: 'SmartFlix',
      packageName: 'com.iptvsmartflixplayer',
      bgValue: 0xFFFFE7C2,
      fgValue: 0xFF6B3E00,
    ),
    _AppShortcut(
      name: 'YTV Pro',
      packageName: 'com.ytv.pronew',
      bgValue: 0xFFE3ECFF,
      fgValue: 0xFF1C438A,
    ),
    _AppShortcut(
      name: 'Play Store',
      packageName: 'com.android.vending',
      bgValue: 0xFFBDF0F1,
      fgValue: 0xFF00696B,
    ),
    _AppShortcut(
      name: 'Settings',
      packageName: 'com.android.tv.settings',
      bgValue: 0xFFFFFFFF,
      fgValue: 0xFF3A0B00,
    ),
  ];

  List<_AppShortcut> _shortcuts = List.of(_defaultShortcuts);
  late String _volumeTarget; // tv | pc | phone
  bool _volumeTargetManuallyChosen = false;
  double? _phoneVolume;
  bool _phoneMuted = false;

  String? _longPressBadge;
  Timer? _longPressBadgeTimer;

  bool _voicePanelOpen = false;
  bool _voiceListening = false;
  String _voiceMicMode = 'auto'; // auto | phone | pc
  String _voiceLang = 'auto'; // auto | ar | fr | en
  String? _voiceAppHint; // null (Auto) | youtube | playstore | netflix | spotify | stremio
  String? _localVoiceSessionId;
  String? _voiceError;
  double _voiceRmsDb = -60.0;
  final TextEditingController _voiceQueryCtrl = TextEditingController();
  StreamSubscription<Map<String, dynamic>>? _voiceSub;

  late bool _keyboardOpen;
  final TextEditingController _kbCtrl = TextEditingController();
  final FocusNode _kbFocus = FocusNode();

  bool _mouseMode = false;
  bool _mousePadTouching = false;
  bool _mouseLeftDragLocked = false;
  static const double _mouseSensitivity = 1.8;
  final Map<int, Offset> _mousePointers = {};
  int _mouseMaxFingers = 0;
  DateTime? _mouseGestureStart;
  double _mouseTotalTravel = 0;
  int? _mouseScrollPointer;
  double _pendingMouseDx = 0;
  double _pendingMouseDy = 0;
  double _pendingMouseScrollDx = 0;
  double _pendingMouseScrollDy = 0;
  Timer? _mouseFlushTimer;

  bool _nowPlayingAtBottom = false;
  bool _nowPlayingCollapsed = false;
  double _nowPlayingDragOffset = 0.0;

  Timer? _positionTicker;
  double? _scrubPosMs;
  int _mediaBasePosMs = 0;
  DateTime? _mediaSyncedAt;
  String _mediaTrackKey = '';

  @override
  void initState() {
    super.initState();
    _keyboardOpen = widget.showKeyboardBar;
    _volumeTarget = _target == 'pc' ? 'pc' : 'tv';
    _syncMediaClock(_activePlayerMedia, notify: false);
    _positionTicker = Timer.periodic(const Duration(seconds: 1), (_) {
      final media = _activePlayerMedia;
      if (!mounted ||
          _scrubPosMs != null ||
          media == null ||
          media['status'] != 'playing') {
        return;
      }
      setState(() {});
    });
    _loadShortcuts();
    _loadNowPlayingLayout();
    _voiceSub =
        widget.platformBridge?.voiceEventStream.listen(_onLocalVoiceEvent);
  }

  @override
  void dispose() {
    _positionTicker?.cancel();
    _longPressBadgeTimer?.cancel();
    _mouseFlushTimer?.cancel();
    _voiceSub?.cancel();
    _voiceQueryCtrl.dispose();
    _kbCtrl.dispose();
    _kbFocus.dispose();
    super.dispose();
  }

  void _syncMediaClock(Map<String, dynamic>? media, {bool notify = true}) {
    final key =
        '${media?['target'] ?? _target}|${media?['player'] ?? ''}|${media?['title'] ?? ''}';
    final pos = (media?['position_ms'] as num?)?.toInt();
    final status = (media?['status'] as String?) ?? 'stopped';
    final trackChanged = key != _mediaTrackKey;
    _mediaTrackKey = key;
    if (trackChanged) {
      _scrubPosMs = null;
    }
    if (pos != null && pos >= 0) {
      _mediaBasePosMs = pos;
      _mediaSyncedAt = status == 'playing' ? DateTime.now() : null;
    } else if (trackChanged) {
      _mediaBasePosMs = 0;
      _mediaSyncedAt = null;
    } else if (status != 'playing') {
      _mediaSyncedAt = null;
    }
    if (notify && mounted) {
      setState(() {});
    }
  }

  int? _interpolatedPosMs(Map<String, dynamic>? media) {
    final rawPos = (media?['position_ms'] as num?)?.toInt();
    final durMs = (media?['duration_ms'] as num?)?.toInt();
    final status = (media?['status'] as String?) ?? 'stopped';
    if (rawPos == null && _mediaBasePosMs == 0) return null;
    var pos = rawPos != null && _mediaSyncedAt == null ? rawPos : _mediaBasePosMs;
    if (status == 'playing' && _mediaSyncedAt != null) {
      pos += DateTime.now().difference(_mediaSyncedAt!).inMilliseconds;
    }
    if (pos < 0) pos = 0;
    if (durMs != null && durMs > 0 && pos > durMs) pos = durMs;
    return pos;
  }

  @override
  void didUpdateWidget(covariant RemoteScreen oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.target != oldWidget.target && !_volumeTargetManuallyChosen) {
      _volumeTarget = _target == 'pc' ? 'pc' : 'tv';
    }
    if (widget.tvMedia != oldWidget.tvMedia ||
        widget.pcMedia != oldWidget.pcMedia ||
        widget.target != oldWidget.target) {
      _syncMediaClock(_activePlayerMedia, notify: false);
    }
    if (widget.openVoiceSeq != oldWidget.openVoiceSeq) {
      _openVoiceSearch();
    }
    if (widget.showKeyboardBar != oldWidget.showKeyboardBar) {
      _keyboardOpen = widget.showKeyboardBar;
      if (_keyboardOpen) {
        WidgetsBinding.instance.addPostFrameCallback((_) {
          if (mounted) _kbFocus.requestFocus();
        });
      }
    }
  }

  Future<void> _loadShortcuts() async {
    try {
      final raw = await _storage.read(key: _shortcutsKey);
      if (raw == null || raw.isEmpty) return;
      final list = (jsonDecode(raw) as List)
          .map((e) => _AppShortcut.fromJson(Map<String, dynamic>.from(e as Map)))
          .toList();
      if (list.isNotEmpty && mounted) {
        setState(() => _shortcuts = list);
      }
    } catch (_) {}
  }

  Future<void> _loadNowPlayingLayout() async {
    try {
      final atBottomRaw = await _storage.read(key: _nowPlayingBottomKey);
      final collapsedRaw = await _storage.read(key: _nowPlayingCollapsedKey);
      if (!mounted) return;
      setState(() {
        _nowPlayingAtBottom = atBottomRaw == 'true';
        _nowPlayingCollapsed = collapsedRaw == 'true';
      });
    } catch (_) {}
  }

  void _saveNowPlayingLayout() {
    unawaited(
      _storage.write(
        key: _nowPlayingBottomKey,
        value: _nowPlayingAtBottom.toString(),
      ),
    );
    unawaited(
      _storage.write(
        key: _nowPlayingCollapsedKey,
        value: _nowPlayingCollapsed.toString(),
      ),
    );
  }

  void _handleNowPlayingSlide({double deltaY = 0, double velocityY = 0}) {
    final bool isUp = deltaY <= -28 || (deltaY <= -8 && velocityY <= -260) || velocityY <= -380;
    final bool isDown = deltaY >= 28 || (deltaY >= 8 && velocityY >= 260) || velocityY >= 380;
    if (!isUp && !isDown) {
      if (_nowPlayingDragOffset != 0) {
        setState(() => _nowPlayingDragOffset = 0.0);
      }
      return;
    }

    HapticFeedback.selectionClick();
    setState(() {
      _nowPlayingDragOffset = 0.0;
      if (isUp) {
        if (_nowPlayingAtBottom && _nowPlayingCollapsed) {
          _nowPlayingCollapsed = false;
        } else if (_nowPlayingAtBottom) {
          _nowPlayingAtBottom = false;
        } else if (!_nowPlayingCollapsed) {
          _nowPlayingCollapsed = true;
        }
      } else {
        if (!_nowPlayingAtBottom && _nowPlayingCollapsed) {
          _nowPlayingCollapsed = false;
        } else if (!_nowPlayingAtBottom) {
          _nowPlayingAtBottom = true;
        } else if (!_nowPlayingCollapsed) {
          _nowPlayingCollapsed = true;
        }
      }
    });
    _saveNowPlayingLayout();
  }

  void _toggleNowPlayingPosition() {
    HapticFeedback.selectionClick();
    setState(() {
      _nowPlayingAtBottom = !_nowPlayingAtBottom;
      _nowPlayingCollapsed = false;
      _nowPlayingDragOffset = 0.0;
    });
    _saveNowPlayingLayout();
  }

  void _toggleNowPlayingCollapsed() {
    HapticFeedback.selectionClick();
    setState(() {
      _nowPlayingCollapsed = !_nowPlayingCollapsed;
      _nowPlayingDragOffset = 0.0;
    });
    _saveNowPlayingLayout();
  }

  Future<void> _saveShortcuts() async {
    try {
      final raw = jsonEncode(_shortcuts.map((s) => s.toJson()).toList());
      await _storage.write(key: _shortcutsKey, value: raw);
    } catch (_) {}
  }

  DateTime? _lastOfflineToastAt;

  void _notifyOfflineAndReconnect(String target) {
    final now = DateTime.now();
    if (_lastOfflineToastAt != null &&
        now.difference(_lastOfflineToastAt!) < const Duration(seconds: 3)) {
      return;
    }
    _lastOfflineToastAt = now;
    widget.onReconnect?.call();
    if (!mounted) return;
    final label = target == 'pc' ? 'PC Hub' : 'Android TV';
    ScaffoldMessenger.of(context)
      ..hideCurrentSnackBar()
      ..showSnackBar(
        SnackBar(
          content: Text('Reconnecting to $label…'),
          duration: const Duration(seconds: 2),
        ),
      );
  }

  void _dispatchMessage(EcosystemMessage msg, {String? targetOverride}) {
    final effectiveTarget = targetOverride ?? (_target == 'pc' ? 'pc' : 'tv');
    final cb = widget.onSendMessage;
    if (cb != null) {
      unawaited(
        cb(msg, target: effectiveTarget).then((ok) {
          if (!ok && mounted) {
            _notifyOfflineAndReconnect(effectiveTarget);
          }
        }),
      );
      return;
    }
    if (widget.wsClient.send(msg)) return;
    final bridge = widget.platformBridge;
    if (bridge != null) {
      unawaited(
        bridge.sendNativeRemoteMessage(effectiveTarget, msg.toJson()).then((ok) {
          if (!ok && mounted) {
            _notifyOfflineAndReconnect(effectiveTarget);
          }
        }),
      );
    } else {
      _notifyOfflineAndReconnect(effectiveTarget);
    }
  }

  void _sendKey(String key, {bool longPress = false}) {
    if (longPress) {
      HapticFeedback.heavyImpact();
      _flashLongPressBadge(key);
    } else {
      HapticFeedback.lightImpact();
    }
    _dispatchMessage(
      EcosystemMessage.keyAction(
        widget.deviceId,
        key,
        longPress: longPress,
        target: _target == 'pc' ? 'pc' : 'tv',
      ),
    );
  }

  String get _target =>
      widget.target ?? (widget.tvMedia?['target'] as String?) ?? 'tv';

  Map<String, dynamic>? get _activePlayerMedia =>
      _target == 'pc' ? (widget.pcMedia ?? widget.tvMedia) : widget.tvMedia;

  void _sendMedia(String action, {double? volume, int? positionMs}) {
    HapticFeedback.selectionClick();
    if (_target == 'pc') {
      if (widget.onControlPcMedia != null) {
        widget.onControlPcMedia!(action, volume: volume, positionMs: positionMs);
        return;
      }
    } else if (widget.onControlTvMedia != null) {
      widget.onControlTvMedia!(action, volume: volume, positionMs: positionMs);
      return;
    }
    _dispatchMessage(
      EcosystemMessage.mediaControl(
        deviceId: widget.deviceId,
        action: action,
        volume: volume,
        positionMs: positionMs,
        target: _target,
      ),
    );
  }

  Future<void> _cycleVolumeTarget() async {
    HapticFeedback.selectionClick();
    final next = switch (_volumeTarget) {
      'tv' => 'pc',
      'pc' => 'phone',
      _ => 'tv',
    };
    setState(() {
      _volumeTarget = next;
      _volumeTargetManuallyChosen = true;
    });
    if (next == 'phone' && widget.platformBridge != null) {
      final info = await widget.platformBridge!.getLocalVolume();
      if (info != null && mounted) {
        setState(() {
          _phoneVolume = (info['volume'] as num?)?.toDouble();
          _phoneMuted = info['muted'] == true;
        });
      }
    }
  }

  Future<void> _stepVolume(int direction) async {
    HapticFeedback.selectionClick();
    final action = direction > 0
        ? 'volume_up'
        : (direction < 0 ? 'volume_down' : 'volume_mute');

    if (_volumeTarget == 'phone') {
      if (widget.onControlPhoneVolume != null) {
        widget.onControlPhoneVolume!(direction);
        return;
      }
      final info = await widget.platformBridge?.adjustLocalVolume(direction);
      if (info != null && mounted) {
        setState(() {
          _phoneVolume = (info['volume'] as num?)?.toDouble();
          _phoneMuted = info['muted'] == true;
        });
      }
      return;
    }

    if (_volumeTarget == 'pc') {
      if (widget.onControlPcMedia != null) {
        widget.onControlPcMedia!(action);
        return;
      }
      _dispatchMessage(
        EcosystemMessage.mediaControl(
          deviceId: widget.deviceId,
          action: action,
          target: 'pc',
        ),
        targetOverride: 'pc',
      );
      return;
    }

    // TV Master Volume
    if (widget.onControlTvMedia != null) {
      widget.onControlTvMedia!(action);
      return;
    }
    _dispatchMessage(
      EcosystemMessage.mediaControl(
        deviceId: widget.deviceId,
        action: action,
        target: 'tv',
      ),
      targetOverride: 'tv',
    );
  }

  String _volumeTargetCode() => switch (_volumeTarget) {
        'pc' => 'PC',
        'phone' => 'PH',
        _ => 'TV',
      };

  double? _activeVolumeScalar() {
    if (_volumeTarget == 'phone') return _phoneVolume;
    if (_volumeTarget == 'pc') {
      final pc = widget.pcMedia;
      if (pc?['volume'] is num) return (pc!['volume'] as num).toDouble();
      if (widget.tvMedia?['target'] == 'pc' && widget.tvMedia?['volume'] is num) {
        return (widget.tvMedia!['volume'] as num).toDouble();
      }
      return null;
    }
    final raw = widget.tvMedia?['volume'];
    return raw is num ? raw.toDouble() : null;
  }

  bool _activeVolumeMuted() {
    if (_volumeTarget == 'phone') return _phoneMuted;
    if (_volumeTarget == 'pc') return widget.pcMedia?['muted'] == true;
    return widget.tvMedia?['muted'] == true;
  }

  void _onLocalVoiceEvent(Map<String, dynamic> ev) {
    final activeSid = _localVoiceSessionId;
    if (activeSid == null || ev['sessionId'] != activeSid) return;
    final kind = (ev['event'] as String?) ?? '';
    switch (kind) {
      case 'rms':
        final db = (ev['rmsDb'] as num?)?.toDouble() ?? -60.0;
        if (mounted) setState(() => _voiceRmsDb = db);
        break;
      case 'partial':
        final q = (ev['query'] as String?) ?? '';
        if (mounted) {
          setState(() {
            _voiceQueryCtrl.text = q;
            _voiceQueryCtrl.selection =
                TextSelection.collapsed(offset: q.length);
            _voiceError = null;
          });
        }
        break;
      case 'result':
        final q = ((ev['query'] as String?) ?? '').trim();
        _localVoiceSessionId = null;
        if (mounted) {
          setState(() {
            _voiceListening = false;
            if (q.isNotEmpty) {
              _voiceQueryCtrl.text = q;
              _voiceQueryCtrl.selection =
                  TextSelection.collapsed(offset: q.length);
            }
          });
        }
        if (q.isNotEmpty) {
          _submitVoiceSearchQuery(q, micSource: 'phone');
        }
        break;
      case 'error':
        final msg = (ev['message'] as String?) ?? 'Could not hear speech';
        _localVoiceSessionId = null;
        if (mounted) {
          setState(() {
            _voiceListening = false;
            _voiceError = msg;
          });
        }
        break;
    }
  }

  Future<void> _openVoiceSearch() async {
    HapticFeedback.selectionClick();
    setState(() {
      _voicePanelOpen = true;
      _voiceError = null;
    });
    await _startVoiceCapture();
  }

  Future<void> _startVoiceCapture() async {
    if (_voiceMicMode == 'pc') {
      final pcMsg = EcosystemMessage.tvVoiceSearch(
        deviceId: widget.deviceId,
        action: 'start_pc_mic',
        language: _voiceLang,
        micSource: 'pc',
      );
      if (widget.onSendPcVoiceMessage != null && widget.pcConnected) {
        widget.onSendPcVoiceMessage!(pcMsg);
        setState(() {
          _voiceListening = true;
          _voiceError = null;
        });
      } else if (widget.pcConnected) {
        widget.wsClient.send(pcMsg);
        setState(() {
          _voiceListening = true;
          _voiceError = null;
        });
      } else {
        setState(() {
          _voiceListening = false;
          _voiceError = 'Connect PC Hub to use PC Mic, or switch to Phone Mic';
        });
      }
      return;
    }

    final sid = 'vs-phone-${DateTime.now().millisecondsSinceEpoch}';
    _localVoiceSessionId = sid;
    setState(() {
      _voiceListening = true;
      _voiceError = null;
      _voiceRmsDb = -48.0;
    });

    final bridge = widget.platformBridge;
    if (bridge == null) return;
    final ok = await bridge.startTvVoiceListening(
      sessionId: sid,
      language: _voiceLang,
    );
    if (!ok && mounted) {
      _localVoiceSessionId = null;
      setState(() {
        _voiceListening = false;
        _voiceError = 'Grant Microphone permission on Phone or type below';
      });
    }
  }

  Future<void> _stopVoiceCapture() async {
    _localVoiceSessionId = null;
    setState(() => _voiceListening = false);
    await widget.platformBridge?.stopTvVoiceListening();
  }

  void _submitVoiceSearchQuery(String raw, {String? micSource}) {
    final clean = raw.trim();
    if (clean.isEmpty) return;
    HapticFeedback.mediumImpact();
    _dispatchMessage(
      EcosystemMessage.tvVoiceSearch(
        deviceId: widget.deviceId,
        action: 'submit',
        query: clean,
        micSource: micSource ?? (_voiceMicMode == 'auto' ? 'phone' : _voiceMicMode),
        appHint: _voiceAppHint,
        rmsDb: _voiceRmsDb,
      ),
    );
    if (mounted) {
      setState(() {
        _voiceListening = false;
        _longPressBadge = 'Searching TV: $clean';
      });
      _longPressBadgeTimer?.cancel();
      _longPressBadgeTimer = Timer(const Duration(seconds: 2), () {
        if (mounted) setState(() => _longPressBadge = null);
      });
    }
  }

  void _toggleKeyboardBar() {
    HapticFeedback.selectionClick();
    final next = !_keyboardOpen;
    setState(() => _keyboardOpen = next);
    if (next) {
      widget.onOpenKeyboard?.call();
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) _kbFocus.requestFocus();
      });
    } else {
      widget.onCloseKeyboard?.call();
    }
  }

  void _sendTvTextInput(String raw, {bool pressEnter = false, bool clear = true}) {
    if (raw.isEmpty) {
      if (pressEnter) _sendKey('Return');
      return;
    }
    HapticFeedback.selectionClick();
    final payload = pressEnter && !raw.endsWith('\n') ? '$raw\n' : raw;
    _dispatchMessage(
      EcosystemMessage.textInput(
        widget.deviceId,
        payload,
        target: _target == 'pc' ? 'pc' : 'tv',
      ),
    );
    if (clear) _kbCtrl.clear();
  }

  Future<void> _pasteClipboardIntoTvBar() async {
    HapticFeedback.selectionClick();
    final data = await Clipboard.getData(Clipboard.kTextPlain);
    final txt = data?.text ?? '';
    if (txt.isEmpty) return;
    _kbCtrl.text = txt;
    _kbCtrl.selection = TextSelection.collapsed(offset: txt.length);
    if (mounted) setState(() {});
  }

  void _flashLongPressBadge(String key) {
    const labels = {
      'DpadCenter': 'OK',
      'Home': 'Home',
      'Back': 'Back',
      'Menu': 'Menu',
      'Power': 'Power',
      'MediaPlayPause': 'Play/Pause',
    };
    _longPressBadgeTimer?.cancel();
    setState(() => _longPressBadge = 'Long-press · ${labels[key] ?? key}');
    _longPressBadgeTimer = Timer(const Duration(milliseconds: 1100), () {
      if (mounted) {
        setState(() => _longPressBadge = null);
      }
    });
  }

  static bool _looksRtl(String text) {
    for (final rune in text.runes) {
      if ((rune >= 0x0590 && rune <= 0x08FF) ||
          (rune >= 0xFB50 && rune <= 0xFEFC)) {
        return true;
      }
      if ((rune >= 0x0041 && rune <= 0x007A)) {
        return false;
      }
    }
    return false;
  }

  static String _formatPosMs(int? ms) {
    if (ms == null || ms < 0) return '';
    final total = ms ~/ 1000;
    final h = total ~/ 3600;
    final m = (total % 3600) ~/ 60;
    final s = total % 60;
    String two(int n) => n.toString().padLeft(2, '0');
    return h > 0 ? '$h:${two(m)}:${two(s)}' : '$m:${two(s)}';
  }

  void _launchApp(_AppShortcut app) {
    HapticFeedback.mediumImpact();
    _dispatchMessage(
      EcosystemMessage.launchApp(
        widget.deviceId,
        app.packageName,
        appName: app.name,
        target: _target == 'pc' ? 'pc' : 'tv',
      ),
    );
  }

  Future<void> _addCustomShortcut() async {
    final nameCtrl = TextEditingController();
    final pkgCtrl = TextEditingController();
    final added = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Add Favorite TV App'),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            TextField(
              controller: nameCtrl,
              decoration: const InputDecoration(
                labelText: 'App Name',
                hintText: 'Plex, Disney+...',
              ),
            ),
            const SizedBox(height: 10),
            TextField(
              controller: pkgCtrl,
              decoration: const InputDecoration(
                labelText: 'Package ID',
                hintText: 'com.plexapp.android',
              ),
            ),
          ],
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(ctx, true),
            child: const Text('Add'),
          ),
        ],
      ),
    );
    if (added != true) return;
    if (!mounted) return;
    final name = nameCtrl.text.trim();
    final pkg = pkgCtrl.text.trim();
    if (name.isEmpty || pkg.isEmpty) return;

    final cs = Theme.of(context).colorScheme;
    setState(() {
      _shortcuts.add(_AppShortcut(
        name: name,
        packageName: pkg,
        bgValue: cs.primaryContainer.toARGB32(),
        fgValue: cs.onPrimaryContainer.toARGB32(),
      ));
    });
    await _saveShortcuts();
  }

  Future<void> _removeShortcut(int index) async {
    final removed = _shortcuts[index];
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text('Remove ${removed.name}?'),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(ctx, true),
            child: const Text('Remove'),
          ),
        ],
      ),
    );
    if (ok == true) {
      setState(() => _shortcuts.removeAt(index));
      await _saveShortcuts();
    }
  }

  Color _tonalSurface(ColorScheme cs) => cs.brightness == Brightness.dark
      ? cs.surfaceContainerHigh
      : cs.surfaceContainerLow;

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final tonal = _tonalSurface(cs);

    return SingleChildScrollView(
      physics: _mousePadTouching ? const NeverScrollableScrollPhysics() : null,
      padding: EdgeInsets.only(bottom: widget.bottomPadding),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (!widget.isTargetConnected) ...[
            Material(
              key: const Key('remote_offline_banner'),
              color: cs.errorContainer,
              borderRadius: BorderRadius.circular(20),
              child: InkWell(
                borderRadius: BorderRadius.circular(20),
                onTap: () {
                  HapticFeedback.selectionClick();
                  widget.onReconnect?.call();
                },
                child: Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 11),
                  child: Row(
                    children: [
                      Icon(Icons.wifi_off_rounded,
                          size: 18, color: cs.onErrorContainer),
                      const SizedBox(width: 8),
                      Expanded(
                        child: Text(
                          '${_target == 'pc' ? 'PC Hub' : 'Android TV'} not connected · Tap to reconnect',
                          style: TextStyle(
                            fontSize: 12,
                            fontWeight: FontWeight.w800,
                            color: cs.onErrorContainer,
                          ),
                        ),
                      ),
                      Text(
                        'Reconnect',
                        style: TextStyle(
                          fontSize: 12,
                          fontWeight: FontWeight.w900,
                          color: cs.onErrorContainer,
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
            const SizedBox(height: 12),
          ],
          // Favorite TV Apps Strip
          SizedBox(
            height: 40,
            child: ListView.separated(
              scrollDirection: Axis.horizontal,
              itemCount: _shortcuts.length + 1,
              separatorBuilder: (_, __) => const SizedBox(width: 10),
              itemBuilder: (_, i) {
                if (i == _shortcuts.length) {
                  return ActionChip(
                    avatar: Icon(Icons.add_rounded, size: 17, color: cs.primary),
                    label: Text(
                      'Add',
                      style: TextStyle(
                        fontWeight: FontWeight.w700,
                        fontSize: 13,
                        color: cs.onSurface,
                      ),
                    ),
                    backgroundColor: tonal,
                    side: BorderSide.none,
                    shape: const StadiumBorder(),
                    onPressed: _addCustomShortcut,
                  );
                }
                final app = _shortcuts[i];
                final dotColor = app.bgValue == 0xFFFFFFFF
                    ? cs.primary
                    : (cs.brightness == Brightness.dark &&
                            Color(app.fgValue).computeLuminance() < 0.18
                        ? Color(app.bgValue)
                        : Color(app.fgValue));
                return GestureDetector(
                  onLongPress: () => _removeShortcut(i),
                  child: FilledButton(
                    style: FilledButton.styleFrom(
                      backgroundColor: tonal,
                      foregroundColor: cs.onSurface,
                      elevation: 0,
                      padding: const EdgeInsets.symmetric(horizontal: 15),
                      shape: const StadiumBorder(),
                      textStyle: const TextStyle(
                        fontWeight: FontWeight.w700,
                        fontSize: 13,
                      ),
                    ),
                    onPressed: () => _launchApp(app),
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Container(
                          width: 8,
                          height: 8,
                          decoration: BoxDecoration(
                            color: dotColor,
                            shape: BoxShape.circle,
                          ),
                        ),
                        const SizedBox(width: 7),
                        Text(app.name),
                      ],
                    ),
                  ),
                );
              },
            ),
          ),

          const SizedBox(height: 12),

          if (_voicePanelOpen) ...[
            _buildVoiceSearchPanel(cs),
            const SizedBox(height: 12),
          ],

          if (!_nowPlayingAtBottom) ...[
            // Merged Unified Media Player Card (slideable up/down)
            _buildUnifiedMediaPlayerCard(cs),
            const SizedBox(height: 14),
          ],

          // 4 Minimal Quick Action Buttons: Power, Voice, Input, More
          Row(
            mainAxisAlignment: MainAxisAlignment.spaceEvenly,
            children: [
              _circlePill(
                key: const Key('remote_btn_power'),
                cs: cs,
                icon: Icons.power_settings_new_rounded,
                label: 'Power',
                bg: cs.errorContainer,
                fg: cs.onErrorContainer,
                onTap: () => _sendKey('Power'),
                onLongPress: () => _sendKey('Power', longPress: true),
              ),
              _circlePill(
                key: const Key('remote_btn_voice'),
                cs: cs,
                icon: Icons.mic_rounded,
                label: 'Voice',
                bg: _voicePanelOpen ? cs.primary : cs.primaryContainer,
                fg: _voicePanelOpen ? cs.onPrimary : cs.onPrimaryContainer,
                onTap: () {
                  if (_voicePanelOpen) {
                    _stopVoiceCapture();
                    setState(() => _voicePanelOpen = false);
                  } else {
                    _openVoiceSearch();
                  }
                },
                onLongPress: () => _sendKey('Voice', longPress: true),
              ),
              _circlePill(
                key: const Key('remote_btn_input'),
                cs: cs,
                icon: Icons.input_rounded,
                label: 'Input',
                bg: tonal,
                fg: cs.onSurface,
                onTap: () => _sendKey('TvInput'),
              ),
              _circlePill(
                key: const Key('remote_btn_more'),
                cs: cs,
                icon: Icons.dialpad_rounded,
                label: 'More',
                bg: tonal,
                fg: cs.onSurface,
                onTap: () => _openMoreSheet(cs),
              ),
            ],
          ),

          const SizedBox(height: 14),

          if (_target == 'tv') ...[
            _buildDeckModeBar(cs),
            const SizedBox(height: 12),
          ],

          if (_target == 'tv' && _mouseMode)
            _buildTvMouseDeck(cs)
          else
            // Symmetrical Dual Pill Deck: Left VOL Pill | Center D-Pad | Right CH Pill (TV only)
            LayoutBuilder(
              builder: (context, constraints) {
                final dpadSize = constraints.maxWidth < 330 ? 180.0 : 196.0;
                return Row(
                  mainAxisAlignment: MainAxisAlignment.spaceEvenly,
                  crossAxisAlignment: CrossAxisAlignment.center,
                  children: [
                    _buildVolumePill(cs),
                    _buildExpressiveDpad(cs, size: dpadSize),
                    if (_target == 'tv')
                      _buildChannelPill(cs)
                    else
                      const SizedBox(width: 58),
                  ],
                );
              },
            ),

          if (_longPressBadge != null) ...[
            const SizedBox(height: 10),
            Center(
              child: TweenAnimationBuilder<double>(
                key: ValueKey(_longPressBadge),
                tween: Tween(begin: 0.0, end: 1.0),
                duration: const Duration(milliseconds: 150),
                curve: Curves.easeOut,
                builder: (context, t, child) => Opacity(
                  opacity: t,
                  child: Transform.scale(
                    scale: 0.95 + 0.05 * t,
                    child: child,
                  ),
                ),
                child: Container(
                  padding: const EdgeInsets.symmetric(
                      horizontal: 12, vertical: 5),
                  decoration: BoxDecoration(
                    color: cs.inverseSurface,
                    borderRadius: BorderRadius.circular(999),
                  ),
                  child: Text(
                    _longPressBadge!,
                    style: TextStyle(
                      fontSize: 11,
                      fontWeight: FontWeight.w800,
                      color: cs.onInverseSurface,
                    ),
                  ),
                ),
              ),
            ),
          ],

          const SizedBox(height: 14),

          // Symmetrical Back & Home Pills Directly Under D-Pad
          Row(
            mainAxisAlignment: MainAxisAlignment.center,
            children: [
              FilledButton.icon(
                key: const Key('remote_btn_back'),
                style: FilledButton.styleFrom(
                  backgroundColor: tonal,
                  foregroundColor: cs.onSurface,
                  elevation: 0,
                  padding: const EdgeInsets.symmetric(
                    horizontal: 24,
                    vertical: 11,
                  ),
                  shape: const StadiumBorder(),
                  textStyle: const TextStyle(
                    fontWeight: FontWeight.w700,
                    fontSize: 14,
                  ),
                ),
                onPressed: () => _sendKey('Back'),
                onLongPress: () => _sendKey('Back', longPress: true),
                icon: const Icon(Icons.arrow_back_rounded, size: 19),
                label: const Text('Back'),
              ),
              const SizedBox(width: 20),
              FilledButton.icon(
                key: const Key('remote_btn_home'),
                style: FilledButton.styleFrom(
                  backgroundColor: cs.primaryContainer,
                  foregroundColor: cs.onPrimaryContainer,
                  elevation: 0,
                  padding: const EdgeInsets.symmetric(
                    horizontal: 24,
                    vertical: 11,
                  ),
                  shape: const StadiumBorder(),
                  textStyle: const TextStyle(
                    fontWeight: FontWeight.w700,
                    fontSize: 14,
                  ),
                ),
                onPressed: () => _sendKey('Home'),
                onLongPress: () => _sendKey('Home', longPress: true),
                icon: const Icon(Icons.home_rounded, size: 19),
                label: const Text('Home'),
              ),
            ],
          ),

          if (_keyboardOpen) ...[
            const SizedBox(height: 16),
            _buildTvKeyboardBar(cs),
          ],

          if (_nowPlayingAtBottom) ...[
            const SizedBox(height: 20),
            _buildUnifiedMediaPlayerCard(cs),
          ],
        ],
      ),
    );
  }

  Widget _buildUnifiedMediaPlayerCard(ColorScheme cs) {
    final media = _activePlayerMedia;
    final status = (media?['status'] as String?) ?? 'stopped';
    final player = (media?['player'] as String?) ??
        (_target == 'pc' ? 'PC Media' : 'Android TV');
    final title = (media?['title'] as String?) ?? '';
    final artist = (media?['artist'] as String?) ?? '';
    final album = (media?['album'] as String?) ?? '';
    final rawPosMs = (media?['position_ms'] as num?)?.toInt();
    final durMs = (media?['duration_ms'] as num?)?.toInt();
    final livePosMs = _interpolatedPosMs(media) ?? rawPosMs;
    final displayPosMs = _scrubPosMs != null ? _scrubPosMs!.round() : livePosMs;
    final posStr = _formatPosMs(displayPosMs);
    final durStr = _formatPosMs(durMs);

    final playing = status == 'playing';
    final paused = status == 'paused';
    final active = status != 'stopped' && title.isNotEmpty;
    final canSeekFlag = media?['can_seek'] as bool?;
    final canAbsoluteSeek = durMs != null &&
        durMs > 0 &&
        (canSeekFlag ?? true) &&
        active;

    final subtitleParts = <String>[
      if (artist.isNotEmpty) artist,
      if (album.isNotEmpty) album,
    ];

    final double progressFraction = (durMs != null && durMs > 0 && displayPosMs != null)
        ? (displayPosMs / durMs).clamp(0.0, 1.0)
        : (active ? (playing ? 0.45 : 0.25) : 0.0);

    final statusLabel = playing ? 'PLAYING' : (paused ? 'PAUSED' : 'READY');

    return GestureDetector(
      key: const Key('now_playing_gesture_detector'),
      behavior: HitTestBehavior.translucent,
      onVerticalDragUpdate: (details) {
        setState(() {
          _nowPlayingDragOffset =
              (_nowPlayingDragOffset + details.delta.dy).clamp(-48.0, 48.0);
        });
      },
      onVerticalDragEnd: (details) {
        _handleNowPlayingSlide(
          deltaY: _nowPlayingDragOffset,
          velocityY: details.primaryVelocity ?? 0.0,
        );
      },
      onVerticalDragCancel: () {
        if (_nowPlayingDragOffset != 0.0) {
          setState(() => _nowPlayingDragOffset = 0.0);
        }
      },
      child: Transform.translate(
        offset: Offset(0, _nowPlayingDragOffset),
        child: AnimatedContainer(
          duration: const Duration(milliseconds: 150),
          curve: Curves.easeOutCubic,
          key: const Key('unified_media_player_card'),
          padding: EdgeInsets.fromLTRB(
            18,
            8,
            12,
            _nowPlayingCollapsed ? 8 : 10,
          ),
          decoration: BoxDecoration(
            color: cs.mediaCardSurface,
            borderRadius: BorderRadius.circular(28),
            boxShadow: [
              BoxShadow(
                color: cs.shadow.withValues(alpha: 0.06),
                blurRadius: 14,
                offset: const Offset(0, 4),
              ),
            ],
          ),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Center(
                child: Container(
                  key: const Key('now_playing_drag_handle'),
                  width: 34,
                  height: 4,
                  margin: const EdgeInsets.only(bottom: 4),
                  decoration: BoxDecoration(
                    color: cs.onSurfaceVariant.withValues(alpha: 0.24),
                    borderRadius: BorderRadius.circular(999),
                  ),
                ),
              ),
              Row(
                children: [
                  Container(
                    padding:
                        const EdgeInsets.symmetric(horizontal: 8, vertical: 3),
                    decoration: BoxDecoration(
                      color: playing ? cs.primary : cs.secondaryContainer,
                      borderRadius: BorderRadius.circular(999),
                    ),
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Icon(
                          _target == 'pc'
                              ? Icons.computer_rounded
                              : Icons.tv_rounded,
                          size: 11,
                          color: playing
                              ? cs.onPrimary
                              : cs.onSecondaryContainer,
                        ),
                        const SizedBox(width: 4),
                        Text(
                          statusLabel,
                          style: TextStyle(
                            fontSize: 10,
                            fontWeight: FontWeight.w900,
                            letterSpacing: 0.5,
                            color: playing
                                ? cs.onPrimary
                                : cs.onSecondaryContainer,
                          ),
                        ),
                      ],
                    ),
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: Text(
                      _nowPlayingCollapsed
                          ? (active ? title : player)
                          : player,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      textDirection: _nowPlayingCollapsed && _looksRtl(title)
                          ? TextDirection.rtl
                          : TextDirection.ltr,
                      style: TextStyle(
                        fontSize: 12,
                        fontWeight: FontWeight.w700,
                        color: _nowPlayingCollapsed
                            ? cs.onSurface
                            : cs.onSurfaceVariant,
                      ),
                    ),
                  ),
                  if (_nowPlayingCollapsed)
                    IconButton(
                      key: const Key('media_btn_play_pause'),
                      tooltip: playing ? 'Pause' : 'Play',
                      visualDensity: VisualDensity.compact,
                      constraints:
                          const BoxConstraints(minWidth: 32, minHeight: 32),
                      padding: EdgeInsets.zero,
                      color: cs.primary,
                      onPressed: () => _sendMedia('play_pause'),
                      icon: Icon(
                        playing
                            ? Icons.pause_circle_filled_rounded
                            : Icons.play_circle_filled_rounded,
                        size: 24,
                      ),
                    ),
                  if (widget.onHandoff != null && active)
                    IconButton(
                      key: const Key('media_btn_handoff'),
                      tooltip: widget.handoffTooltip ?? 'Continue elsewhere',
                      visualDensity: VisualDensity.compact,
                      constraints:
                          const BoxConstraints(minWidth: 32, minHeight: 32),
                      padding: EdgeInsets.zero,
                      color: cs.primary,
                      onPressed: () {
                        HapticFeedback.selectionClick();
                        widget.onHandoff?.call();
                      },
                      icon: const Icon(Icons.cast_connected_rounded, size: 19),
                    ),
                  IconButton(
                    key: const Key('now_playing_toggle_collapse'),
                    tooltip: _nowPlayingCollapsed ? 'Expand' : 'Collapse',
                    visualDensity: VisualDensity.compact,
                    constraints:
                        const BoxConstraints(minWidth: 32, minHeight: 32),
                    padding: EdgeInsets.zero,
                    color: cs.onSurfaceVariant,
                    onPressed: _toggleNowPlayingCollapsed,
                    icon: Icon(
                      _nowPlayingCollapsed
                          ? Icons.keyboard_arrow_down_rounded
                          : Icons.keyboard_arrow_up_rounded,
                      size: 20,
                    ),
                  ),
                  PopupMenuButton<String>(
                    key: const Key('media_btn_more'),
                    tooltip: 'More playback options',
                    icon: Icon(
                      Icons.more_horiz_rounded,
                      size: 20,
                      color: cs.onSurfaceVariant,
                    ),
                    padding: EdgeInsets.zero,
                    constraints: const BoxConstraints(minWidth: 32),
                    shape: RoundedRectangleBorder(
                      borderRadius: BorderRadius.circular(18),
                    ),
                    onSelected: (value) {
                      switch (value) {
                        case 'stop':
                          _sendMedia('stop');
                          break;
                        case 'rewind':
                          _sendMedia('rewind');
                          break;
                        case 'fast_forward':
                          _sendMedia('fast_forward');
                          break;
                        case 'move':
                          _toggleNowPlayingPosition();
                          break;
                      }
                    },
                    itemBuilder: (ctx) => [
                      const PopupMenuItem<String>(
                        key: Key('media_action_rewind'),
                        value: 'rewind',
                        child: Row(
                          children: [
                            Icon(Icons.fast_rewind_rounded, size: 18),
                            SizedBox(width: 10),
                            Text('Rewind 10s'),
                          ],
                        ),
                      ),
                      const PopupMenuItem<String>(
                        key: Key('media_action_ffwd'),
                        value: 'fast_forward',
                        child: Row(
                          children: [
                            Icon(Icons.fast_forward_rounded, size: 18),
                            SizedBox(width: 10),
                            Text('Forward 10s'),
                          ],
                        ),
                      ),
                      const PopupMenuItem<String>(
                        key: Key('media_action_stop'),
                        value: 'stop',
                        child: Row(
                          children: [
                            Icon(Icons.stop_rounded, size: 18),
                            SizedBox(width: 10),
                            Text('Stop'),
                          ],
                        ),
                      ),
                      PopupMenuItem<String>(
                        key: const Key('media_action_move'),
                        value: 'move',
                        child: Row(
                          children: [
                            Icon(
                              _nowPlayingAtBottom
                                  ? Icons.vertical_align_top_rounded
                                  : Icons.vertical_align_bottom_rounded,
                              size: 18,
                            ),
                            const SizedBox(width: 10),
                            Text(
                              _nowPlayingAtBottom
                                  ? 'Move to top'
                                  : 'Move to bottom',
                            ),
                          ],
                        ),
                      ),
                    ],
                  ),
                ],
              ),
              if (!_nowPlayingCollapsed) ...[
                const SizedBox(height: 4),
                Padding(
                  padding: const EdgeInsets.only(right: 6),
                  child: Text(
                    active ? title : 'No active media on ${_target.toUpperCase()}',
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    textDirection:
                        _looksRtl(title) ? TextDirection.rtl : TextDirection.ltr,
                    style: TextStyle(
                      fontSize: 15,
                      fontWeight: FontWeight.w800,
                      height: 1.25,
                      color: cs.onSurface,
                    ),
                  ),
                ),
                if (subtitleParts.isNotEmpty) ...[
                  const SizedBox(height: 2),
                  Padding(
                    padding: const EdgeInsets.only(right: 6),
                    child: Text(
                      subtitleParts.join(' · '),
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      textDirection: _looksRtl(subtitleParts.first)
                          ? TextDirection.rtl
                          : TextDirection.ltr,
                      style: TextStyle(
                        fontSize: 12,
                        fontWeight: FontWeight.w600,
                        color: cs.onSurfaceVariant,
                      ),
                    ),
                  ),
                ],
                const SizedBox(height: 4),
                if (canAbsoluteSeek)
                  Padding(
                    padding: const EdgeInsets.only(right: 6),
                    child: SizedBox(
                      height: 30,
                      child: Row(
                        children: [
                          Text(
                            _formatPosMs(displayPosMs ?? 0),
                            maxLines: 1,
                            softWrap: false,
                            style: TextStyle(
                              fontSize: 11,
                              fontWeight: FontWeight.w700,
                              fontFeatures: const [
                                FontFeature.tabularFigures()
                              ],
                              color: _scrubPosMs != null
                                  ? cs.primary
                                  : cs.onSurfaceVariant,
                            ),
                          ),
                          Expanded(
                            child: SliderTheme(
                              data: SliderTheme.of(context).copyWith(
                                trackHeight: 4,
                                overlayShape: const RoundSliderOverlayShape(
                                  overlayRadius: 12,
                                ),
                                thumbShape: const RoundSliderThumbShape(
                                  enabledThumbRadius: 6,
                                ),
                                activeTrackColor: cs.primary,
                                inactiveTrackColor: cs.surfaceContainerHighest,
                                thumbColor: cs.primary,
                              ),
                              child: Slider(
                                key: const Key('unified_media_progress'),
                                min: 0.0,
                                max: durMs.toDouble(),
                                value: (displayPosMs ?? 0)
                                    .clamp(0, durMs)
                                    .toDouble(),
                                onChanged: (val) {
                                  setState(() => _scrubPosMs = val);
                                },
                                onChangeEnd: (val) {
                                  final targetMs = val.round();
                                  setState(() {
                                    _scrubPosMs = null;
                                    _mediaBasePosMs = targetMs;
                                    _mediaSyncedAt =
                                        playing ? DateTime.now() : null;
                                  });
                                  _sendMedia('seek', positionMs: targetMs);
                                },
                              ),
                            ),
                          ),
                          Text(
                            durStr,
                            maxLines: 1,
                            softWrap: false,
                            style: TextStyle(
                              fontSize: 11,
                              fontWeight: FontWeight.w700,
                              fontFeatures: const [
                                FontFeature.tabularFigures()
                              ],
                              color: cs.onSurfaceVariant,
                            ),
                          ),
                        ],
                      ),
                    ),
                  )
                else
                  Padding(
                    padding: const EdgeInsets.only(right: 6),
                    child: Row(
                      children: [
                        if (posStr.isNotEmpty) ...[
                          Text(
                            posStr,
                            maxLines: 1,
                            softWrap: false,
                            style: TextStyle(
                              fontSize: 11,
                              fontWeight: FontWeight.w700,
                              fontFeatures: const [
                                FontFeature.tabularFigures()
                              ],
                              color: cs.onSurfaceVariant,
                            ),
                          ),
                          const SizedBox(width: 10),
                        ],
                        Expanded(
                          child: LayoutBuilder(
                            builder: (context, constraints) => GestureDetector(
                              key: const Key('unified_media_progress'),
                              behavior: HitTestBehavior.opaque,
                              onTapUp: active
                                  ? (details) {
                                      if (details.localPosition.dx <
                                          constraints.maxWidth / 2) {
                                        _sendMedia('rewind');
                                      } else {
                                        _sendMedia('fast_forward');
                                      }
                                    }
                                  : null,
                              child: Padding(
                                padding:
                                    const EdgeInsets.symmetric(vertical: 10),
                                child: ClipRRect(
                                  borderRadius: BorderRadius.circular(999),
                                  child: LinearProgressIndicator(
                                    value: progressFraction,
                                    minHeight: 4,
                                    backgroundColor:
                                        cs.surfaceContainerHighest,
                                    valueColor: AlwaysStoppedAnimation<Color>(
                                        cs.primary),
                                  ),
                                ),
                              ),
                            ),
                          ),
                        ),
                      ],
                    ),
                  ),
                const SizedBox(height: 6),
                Padding(
                  padding: const EdgeInsets.only(right: 6),
                  child: Row(
                    mainAxisAlignment: MainAxisAlignment.center,
                    children: [
                      SizedBox(
                        width: 42,
                        height: 42,
                        child: FilledButton(
                          key: const Key('media_btn_prev'),
                          onPressed: () => _sendMedia('previous'),
                          onLongPress: () => _sendMedia('rewind'),
                          style: FilledButton.styleFrom(
                            backgroundColor: cs.surfaceContainerHighest,
                            foregroundColor: cs.onSurface,
                            elevation: 0,
                            shape: const CircleBorder(),
                            padding: EdgeInsets.zero,
                          ),
                          child: const Icon(Icons.skip_previous_rounded,
                              size: 22),
                        ),
                      ),
                      const SizedBox(width: 24),
                      SizedBox(
                        width: 52,
                        height: 52,
                        child: FilledButton(
                          key: const Key('media_btn_play_pause'),
                          onPressed: () => _sendMedia('play_pause'),
                          onLongPress: () =>
                              _sendKey('MediaPlayPause', longPress: true),
                          style: FilledButton.styleFrom(
                            backgroundColor: cs.primary,
                            foregroundColor: cs.onPrimary,
                            elevation: 0,
                            shape: const CircleBorder(),
                            padding: EdgeInsets.zero,
                          ),
                          child: Icon(
                            playing
                                ? Icons.pause_rounded
                                : Icons.play_arrow_rounded,
                            size: 28,
                          ),
                        ),
                      ),
                      const SizedBox(width: 24),
                      SizedBox(
                        width: 42,
                        height: 42,
                        child: FilledButton(
                          key: const Key('media_btn_next'),
                          onPressed: () => _sendMedia('next'),
                          onLongPress: () => _sendMedia('fast_forward'),
                          style: FilledButton.styleFrom(
                            backgroundColor: cs.surfaceContainerHighest,
                            foregroundColor: cs.onSurface,
                            elevation: 0,
                            shape: const CircleBorder(),
                            padding: EdgeInsets.zero,
                          ),
                          child: const Icon(Icons.skip_next_rounded, size: 22),
                        ),
                      ),
                    ],
                  ),
                ),
              ],
            ],
          ),
        ),
      ),
    );
  }

  Widget _circlePill({
    Key? key,
    required ColorScheme cs,
    required IconData icon,
    required String label,
    required Color bg,
    required Color fg,
    required VoidCallback onTap,
    VoidCallback? onLongPress,
  }) {
    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        Material(
          key: key,
          color: bg,
          shape: const CircleBorder(),
          child: InkWell(
            customBorder: const CircleBorder(),
            onTap: onTap,
            onLongPress: onLongPress,
            child: Padding(
              padding: const EdgeInsets.all(12),
              child: Icon(icon, color: fg, size: 22),
            ),
          ),
        ),
        const SizedBox(height: 4),
        Text(
          label,
          style: TextStyle(
            fontSize: 11,
            fontWeight: FontWeight.w700,
            color: cs.onSurfaceVariant,
          ),
        ),
      ],
    );
  }

  Widget _buildVolumePill(ColorScheme cs) {
    final volScalar = _activeVolumeScalar();
    final volPctText = volScalar != null
        ? '${(volScalar.clamp(0.0, 1.0) * 100).round()}%'
        : null;
    final muted = _activeVolumeMuted();

    return Container(
      key: const Key('vol_pill'),
      width: 58,
      padding: const EdgeInsets.symmetric(vertical: 8),
      decoration: BoxDecoration(
        color: _tonalSurface(cs),
        borderRadius: BorderRadius.circular(999),
        boxShadow: [
          BoxShadow(
            color: cs.shadow.withValues(alpha: 0.07),
            blurRadius: 12,
            offset: const Offset(0, 4),
          ),
        ],
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          _HoldRepeatControl(
            key: const Key('vol_pill_up'),
            semanticLabel: 'Volume Up',
            repeatInterval: const Duration(milliseconds: 120),
            highlightColor: cs.primary.withValues(alpha: 0.14),
            onTrigger: () => _stepVolume(1),
            borderRadius: BorderRadius.circular(24),
            child: Padding(
              padding: const EdgeInsets.all(10),
              child: Icon(
                Icons.keyboard_arrow_up_rounded,
                size: 28,
                color: cs.onSurface,
              ),
            ),
          ),
          Material(
            color: Colors.transparent,
            borderRadius: BorderRadius.circular(14),
            child: InkWell(
              key: const Key('vol_pill_target'),
              borderRadius: BorderRadius.circular(14),
              onTap: _cycleVolumeTarget,
              onLongPress: () => _stepVolume(0),
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 6),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Icon(
                      muted
                          ? Icons.volume_off_rounded
                          : Icons.volume_up_rounded,
                      size: 14,
                      color: cs.primary,
                    ),
                    const SizedBox(height: 1),
                    Text(
                      'VOL',
                      style: TextStyle(
                        fontSize: 11,
                        fontWeight: FontWeight.w900,
                        color: cs.primary,
                      ),
                    ),
                    const SizedBox(height: 2),
                    Container(
                      padding: const EdgeInsets.symmetric(
                          horizontal: 6, vertical: 1),
                      decoration: BoxDecoration(
                        color: cs.primaryContainer,
                        borderRadius: BorderRadius.circular(999),
                      ),
                      child: Text(
                        _volumeTargetCode(),
                        style: TextStyle(
                          fontSize: 9,
                          fontWeight: FontWeight.w900,
                          color: cs.onPrimaryContainer,
                        ),
                      ),
                    ),
                    if (volPctText != null) ...[
                      const SizedBox(height: 2),
                      Text(
                        volPctText,
                        style: TextStyle(
                          fontSize: 10,
                          fontWeight: FontWeight.w700,
                          color: cs.onSurfaceVariant,
                        ),
                      ),
                    ],
                  ],
                ),
              ),
            ),
          ),
          _HoldRepeatControl(
            key: const Key('vol_pill_down'),
            semanticLabel: 'Volume Down',
            repeatInterval: const Duration(milliseconds: 120),
            highlightColor: cs.primary.withValues(alpha: 0.14),
            onTrigger: () => _stepVolume(-1),
            borderRadius: BorderRadius.circular(24),
            child: Padding(
              padding: const EdgeInsets.all(10),
              child: Icon(
                Icons.keyboard_arrow_down_rounded,
                size: 28,
                color: cs.onSurface,
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildChannelPill(ColorScheme cs) {
    return Container(
      key: const Key('ch_pill'),
      width: 58,
      padding: const EdgeInsets.symmetric(vertical: 8),
      decoration: BoxDecoration(
        color: _tonalSurface(cs),
        borderRadius: BorderRadius.circular(999),
        boxShadow: [
          BoxShadow(
            color: cs.shadow.withValues(alpha: 0.07),
            blurRadius: 12,
            offset: const Offset(0, 4),
          ),
        ],
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          _HoldRepeatControl(
            key: const Key('ch_pill_up'),
            semanticLabel: 'Channel Up',
            repeatInterval: const Duration(milliseconds: 120),
            highlightColor: cs.primary.withValues(alpha: 0.14),
            onTrigger: () => _sendKey('ChannelUp'),
            borderRadius: BorderRadius.circular(24),
            child: Padding(
              padding: const EdgeInsets.all(10),
              child: Icon(
                Icons.keyboard_arrow_up_rounded,
                size: 28,
                color: cs.onSurface,
              ),
            ),
          ),
          Padding(
            padding: const EdgeInsets.symmetric(vertical: 14),
            child: Text(
              'CH',
              style: TextStyle(
                fontSize: 11,
                fontWeight: FontWeight.w900,
                color: cs.primary,
              ),
            ),
          ),
          _HoldRepeatControl(
            key: const Key('ch_pill_down'),
            semanticLabel: 'Channel Down',
            repeatInterval: const Duration(milliseconds: 120),
            highlightColor: cs.primary.withValues(alpha: 0.14),
            onTrigger: () => _sendKey('ChannelDown'),
            borderRadius: BorderRadius.circular(24),
            child: Padding(
              padding: const EdgeInsets.all(10),
              child: Icon(
                Icons.keyboard_arrow_down_rounded,
                size: 28,
                color: cs.onSurface,
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildExpressiveDpad(ColorScheme cs, {double size = 204}) {
    final okSize = size * 0.37;
    return Container(
      width: size,
      height: size,
      decoration: BoxDecoration(
        shape: BoxShape.circle,
        color: _tonalSurface(cs),
        boxShadow: [
          BoxShadow(
            color: cs.shadow.withValues(alpha: 0.07),
            blurRadius: 18,
            offset: const Offset(0, 6),
          ),
        ],
      ),
      child: Stack(
        alignment: Alignment.center,
        children: [
          Positioned(
            top: 4,
            child: _HoldRepeatControl(
              semanticLabel: 'D-pad Up',
              highlightColor: cs.primary.withValues(alpha: 0.14),
              onTrigger: () => _sendKey('DpadUp'),
              borderRadius: BorderRadius.circular(28),
              child: Padding(
                padding: const EdgeInsets.all(8),
                child: Icon(
                  Icons.keyboard_arrow_up_rounded,
                  size: 32,
                  color: cs.onSurface,
                ),
              ),
            ),
          ),
          Positioned(
            bottom: 4,
            child: _HoldRepeatControl(
              semanticLabel: 'D-pad Down',
              highlightColor: cs.primary.withValues(alpha: 0.14),
              onTrigger: () => _sendKey('DpadDown'),
              borderRadius: BorderRadius.circular(28),
              child: Padding(
                padding: const EdgeInsets.all(8),
                child: Icon(
                  Icons.keyboard_arrow_down_rounded,
                  size: 32,
                  color: cs.onSurface,
                ),
              ),
            ),
          ),
          Positioned(
            left: 4,
            child: _HoldRepeatControl(
              semanticLabel: 'D-pad Left',
              highlightColor: cs.primary.withValues(alpha: 0.14),
              onTrigger: () => _sendKey('DpadLeft'),
              borderRadius: BorderRadius.circular(28),
              child: Padding(
                padding: const EdgeInsets.all(8),
                child: Icon(
                  Icons.keyboard_arrow_left_rounded,
                  size: 32,
                  color: cs.onSurface,
                ),
              ),
            ),
          ),
          Positioned(
            right: 4,
            child: _HoldRepeatControl(
              semanticLabel: 'D-pad Right',
              highlightColor: cs.primary.withValues(alpha: 0.14),
              onTrigger: () => _sendKey('DpadRight'),
              borderRadius: BorderRadius.circular(28),
              child: Padding(
                padding: const EdgeInsets.all(8),
                child: Icon(
                  Icons.keyboard_arrow_right_rounded,
                  size: 32,
                  color: cs.onSurface,
                ),
              ),
            ),
          ),
          SizedBox(
            width: okSize,
            height: okSize,
            child: FilledButton(
              style: FilledButton.styleFrom(
                backgroundColor: cs.primary,
                foregroundColor: cs.onPrimary,
                shape: const CircleBorder(),
                padding: EdgeInsets.zero,
              ),
              onPressed: () => _sendKey('DpadCenter'),
              onLongPress: () => _sendKey('DpadCenter', longPress: true),
              child: const Text(
                'OK',
                style: TextStyle(fontSize: 18, fontWeight: FontWeight.w900),
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildVoiceSearchPanel(ColorScheme cs) {
    final qText = _voiceQueryCtrl.text;
    final normLevel = ((_voiceRmsDb + 58.0) / 48.0).clamp(0.0, 1.0);
    return Container(
      padding: const EdgeInsets.fromLTRB(16, 14, 16, 14),
      decoration: BoxDecoration(
        color: cs.cardSurface,
        borderRadius: BorderRadius.circular(26),
        border: Border.all(
          color: _voiceListening ? cs.primary : cs.cardBorder,
          width: 1.5,
        ),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              AnimatedContainer(
                duration: const Duration(milliseconds: 120),
                width: 34,
                height: 34,
                decoration: BoxDecoration(
                  shape: BoxShape.circle,
                  color: _voiceListening
                      ? Color.lerp(
                          cs.primary, cs.primaryContainer, normLevel * 0.45)
                      : cs.primaryContainer,
                ),
                child: Icon(
                  _voiceListening ? Icons.graphic_eq_rounded : Icons.mic_rounded,
                  color: _voiceListening ? cs.onPrimary : cs.onPrimaryContainer,
                  size: 18,
                ),
              ),
              const SizedBox(width: 10),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      _voiceListening
                          ? (_voiceMicMode == 'pc'
                              ? 'Listening via PC Mic...'
                              : 'Speak into Phone Mic...')
                          : 'TV Voice Search',
                      style: TextStyle(
                        fontSize: 14,
                        fontWeight: FontWeight.w800,
                        color: cs.onSurface,
                      ),
                    ),
                    Text(
                      _voiceMicMode == 'auto'
                          ? 'Closest mic active · searches current TV app'
                          : 'Mic: ${_voiceMicMode.toUpperCase()}',
                      style: TextStyle(
                        fontSize: 11,
                        fontWeight: FontWeight.w600,
                        color: cs.onSurfaceVariant,
                      ),
                    ),
                  ],
                ),
              ),
              IconButton(
                tooltip: 'Close Voice Search',
                visualDensity: VisualDensity.compact,
                color: cs.onSurface,
                onPressed: () {
                  _stopVoiceCapture();
                  setState(() => _voicePanelOpen = false);
                },
                icon: const Icon(Icons.close_rounded, size: 20),
              ),
            ],
          ),
          const SizedBox(height: 10),
          Wrap(
            spacing: 6,
            runSpacing: 6,
            children: [
              for (final m in const [
                ('auto', 'Auto (Closest)'),
                ('phone', 'Phone Mic'),
                ('pc', 'PC Mic'),
              ])
                ChoiceChip(
                  label: Text(
                    m.$2,
                    style: TextStyle(
                      fontSize: 11,
                      fontWeight: FontWeight.w800,
                      color: _voiceMicMode == m.$1
                          ? cs.onPrimaryContainer
                          : cs.onSurface,
                    ),
                  ),
                  selected: _voiceMicMode == m.$1,
                  selectedColor: cs.primaryContainer,
                  backgroundColor: cs.surfaceContainerHighest,
                  side: BorderSide.none,
                  visualDensity: VisualDensity.compact,
                  onSelected: (_) {
                    setState(() => _voiceMicMode = m.$1);
                    if (_voiceListening) {
                      _stopVoiceCapture().then((_) => _startVoiceCapture());
                    }
                  },
                ),
            ],
          ),
          const SizedBox(height: 6),
          Row(
            children: [
              for (final l in const [
                ('auto', 'Auto'),
                ('ar', 'AR'),
                ('fr', 'FR'),
                ('en', 'EN'),
              ])
                Padding(
                  padding: const EdgeInsets.only(right: 6),
                  child: ChoiceChip(
                    label: Text(
                      l.$2,
                      style: TextStyle(
                        fontSize: 11,
                        fontWeight: FontWeight.w800,
                        color: _voiceLang == l.$1
                            ? cs.onPrimary
                            : cs.onSurfaceVariant,
                      ),
                    ),
                    selected: _voiceLang == l.$1,
                    selectedColor: cs.primary,
                    backgroundColor: cs.surfaceContainerHighest,
                    side: BorderSide.none,
                    visualDensity: VisualDensity.compact,
                    onSelected: (_) => setState(() => _voiceLang = l.$1),
                  ),
                ),
            ],
          ),
          const SizedBox(height: 6),
          SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            child: Row(
              children: [
                for (final appTarget in const [
                  (null, 'Auto App'),
                  ('youtube', 'YouTube'),
                  ('playstore', 'Play Store'),
                  ('netflix', 'Netflix'),
                  ('spotify', 'Spotify'),
                  ('stremio', 'Stremio'),
                ])
                  Padding(
                    padding: const EdgeInsets.only(right: 6),
                    child: ChoiceChip(
                      key: Key('voice_target_${appTarget.$1 ?? 'auto'}'),
                      label: Text(
                        appTarget.$2,
                        style: TextStyle(
                          fontSize: 11,
                          fontWeight: FontWeight.w800,
                          color: _voiceAppHint == appTarget.$1
                              ? cs.onPrimaryContainer
                              : cs.onSurfaceVariant,
                        ),
                      ),
                      selected: _voiceAppHint == appTarget.$1,
                      selectedColor: cs.primaryContainer,
                      backgroundColor: cs.surfaceContainerHighest,
                      side: BorderSide.none,
                      visualDensity: VisualDensity.compact,
                      onSelected: (_) =>
                          setState(() => _voiceAppHint = appTarget.$1),
                    ),
                  ),
              ],
            ),
          ),
          if (_voiceError != null) ...[
            const SizedBox(height: 8),
            Text(
              _voiceError!,
              style: TextStyle(
                fontSize: 12,
                fontWeight: FontWeight.w700,
                color: cs.error,
              ),
            ),
          ],
          const SizedBox(height: 10),
          Row(
            children: [
              Expanded(
                child: TextField(
                  controller: _voiceQueryCtrl,
                  textDirection: _looksRtl(qText)
                      ? TextDirection.rtl
                      : TextDirection.ltr,
                  style: TextStyle(
                    color: cs.onSurface,
                    fontSize: 14,
                    fontWeight: FontWeight.w700,
                  ),
                  decoration: InputDecoration(
                    hintText: 'Say or type what to search on TV...',
                    hintStyle: TextStyle(
                      color: cs.onSurfaceVariant,
                      fontSize: 13,
                    ),
                    filled: true,
                    fillColor: cs.surfaceContainerHighest,
                    isDense: true,
                    contentPadding: const EdgeInsets.symmetric(
                      horizontal: 14,
                      vertical: 11,
                    ),
                    border: OutlineInputBorder(
                      borderRadius: BorderRadius.circular(18),
                      borderSide: BorderSide.none,
                    ),
                    enabledBorder: OutlineInputBorder(
                      borderRadius: BorderRadius.circular(18),
                      borderSide: BorderSide.none,
                    ),
                    focusedBorder: OutlineInputBorder(
                      borderRadius: BorderRadius.circular(18),
                      borderSide: BorderSide(color: cs.primary, width: 1.5),
                    ),
                  ),
                  onChanged: (_) => setState(() {}),
                  onSubmitted: (val) => _submitVoiceSearchQuery(val),
                ),
              ),
              const SizedBox(width: 8),
              FilledButton(
                key: const Key('voice_capture_btn'),
                onPressed: _voiceListening
                    ? _stopVoiceCapture
                    : _startVoiceCapture,
                style: FilledButton.styleFrom(
                  backgroundColor:
                      _voiceListening ? cs.primary : cs.primaryContainer,
                  foregroundColor:
                      _voiceListening ? cs.onPrimary : cs.onPrimaryContainer,
                  padding:
                      const EdgeInsets.symmetric(horizontal: 12, vertical: 11),
                  shape: RoundedRectangleBorder(
                    borderRadius: BorderRadius.circular(18),
                  ),
                ),
                child: Icon(
                  _voiceListening ? Icons.stop_rounded : Icons.mic_rounded,
                  size: 20,
                ),
              ),
              const SizedBox(width: 6),
              FilledButton(
                onPressed: qText.trim().isEmpty
                    ? null
                    : () => _submitVoiceSearchQuery(qText),
                style: FilledButton.styleFrom(
                  backgroundColor: cs.primaryContainer,
                  foregroundColor: cs.onPrimaryContainer,
                  disabledBackgroundColor: cs.surfaceContainerHighest,
                  disabledForegroundColor: cs.onSurfaceVariant,
                  padding:
                      const EdgeInsets.symmetric(horizontal: 14, vertical: 11),
                  shape: RoundedRectangleBorder(
                    borderRadius: BorderRadius.circular(18),
                  ),
                ),
                child: const Icon(Icons.search_rounded, size: 20),
              ),
            ],
          ),
        ],
      ),
    );
  }

  Widget _buildTvKeyboardBar(ColorScheme cs) {
    final kbText = _kbCtrl.text;
    final targetLabel = _target == 'pc' ? 'PC' : 'TV';
    return Container(
      key: const Key('tv_keyboard_bar'),
      padding: const EdgeInsets.fromLTRB(16, 12, 14, 14),
      decoration: BoxDecoration(
        color: cs.mediaCardSurface,
        borderRadius: BorderRadius.circular(24),
        boxShadow: [
          BoxShadow(
            color: cs.shadow.withValues(alpha: 0.06),
            blurRadius: 12,
            offset: const Offset(0, 4),
          ),
        ],
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              Icon(Icons.keyboard_alt_rounded, size: 18, color: cs.primary),
              const SizedBox(width: 8),
              Expanded(
                child: Text(
                  '$targetLabel Keyboard (supports Arabic & UTF-8)',
                  style: TextStyle(
                    fontSize: 12,
                    fontWeight: FontWeight.w800,
                    color: cs.onSurface,
                  ),
                ),
              ),
              IconButton(
                key: const Key('tv_keyboard_paste'),
                tooltip: 'Paste clipboard',
                visualDensity: VisualDensity.compact,
                icon: Icon(Icons.content_paste_rounded, size: 18, color: cs.primary),
                onPressed: _pasteClipboardIntoTvBar,
              ),
              IconButton(
                key: const Key('tv_keyboard_backspace'),
                tooltip: 'Backspace on TV',
                visualDensity: VisualDensity.compact,
                icon: Icon(Icons.backspace_outlined, size: 18, color: cs.onSurface),
                onPressed: () => _sendKey('Backspace'),
              ),
              IconButton(
                key: const Key('tv_keyboard_close'),
                tooltip: 'Close keyboard',
                visualDensity: VisualDensity.compact,
                icon: Icon(Icons.close_rounded, size: 18, color: cs.onSurfaceVariant),
                onPressed: _toggleKeyboardBar,
              ),
            ],
          ),
          const SizedBox(height: 8),
          Row(
            children: [
              Expanded(
                child: TextField(
                  key: const Key('tv_keyboard_field'),
                  controller: _kbCtrl,
                  focusNode: _kbFocus,
                  textDirection:
                      _looksRtl(kbText) ? TextDirection.rtl : TextDirection.ltr,
                  style: TextStyle(
                    color: cs.onSurface,
                    fontSize: 14,
                    fontWeight: FontWeight.w700,
                  ),
                  decoration: InputDecoration(
                    hintText: 'Type text to send to $targetLabel...',
                    hintStyle: TextStyle(
                      color: cs.onSurfaceVariant,
                      fontSize: 13,
                    ),
                    filled: true,
                    fillColor: cs.surfaceContainerHighest,
                    isDense: true,
                    contentPadding: const EdgeInsets.symmetric(
                      horizontal: 14,
                      vertical: 11,
                    ),
                    border: OutlineInputBorder(
                      borderRadius: BorderRadius.circular(18),
                      borderSide: BorderSide.none,
                    ),
                  ),
                  onChanged: (_) => setState(() {}),
                  onSubmitted: (val) =>
                      _sendTvTextInput(val, pressEnter: true),
                ),
              ),
              const SizedBox(width: 8),
              FilledButton(
                key: const Key('tv_keyboard_send'),
                onPressed: kbText.isEmpty
                    ? null
                    : () => _sendTvTextInput(kbText, pressEnter: false),
                style: FilledButton.styleFrom(
                  backgroundColor: cs.primaryContainer,
                  foregroundColor: cs.onPrimaryContainer,
                  padding: const EdgeInsets.symmetric(
                    horizontal: 12,
                    vertical: 11,
                  ),
                  shape: RoundedRectangleBorder(
                    borderRadius: BorderRadius.circular(16),
                  ),
                ),
                child: const Icon(Icons.send_rounded, size: 18),
              ),
              const SizedBox(width: 6),
              FilledButton(
                key: const Key('tv_keyboard_enter'),
                onPressed: () => _sendTvTextInput(kbText, pressEnter: true),
                style: FilledButton.styleFrom(
                  backgroundColor: cs.primary,
                  foregroundColor: cs.onPrimary,
                  padding: const EdgeInsets.symmetric(
                    horizontal: 12,
                    vertical: 11,
                  ),
                  shape: RoundedRectangleBorder(
                    borderRadius: BorderRadius.circular(16),
                  ),
                ),
                child: const Icon(Icons.keyboard_return_rounded, size: 18),
              ),
            ],
          ),
        ],
      ),
    );
  }

  Future<void> _openMoreSheet(ColorScheme cs) async {
    HapticFeedback.selectionClick();
    await showModalBottomSheet<void>(
      context: context,
      showDragHandle: true,
      isScrollControlled: true,
      backgroundColor: cs.surfaceContainerLow,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(28)),
      ),
      builder: (ctx) {
        final sheetCs = Theme.of(ctx).colorScheme;
        final sheetTonal = _tonalSurface(sheetCs);
        return SafeArea(
          child: Padding(
            key: const Key('remote_more_sheet'),
            padding: const EdgeInsets.fromLTRB(20, 4, 20, 20),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Text(
                  'Keypad & More',
                  style: TextStyle(
                    fontSize: 16,
                    fontWeight: FontWeight.w800,
                    color: sheetCs.onSurface,
                  ),
                ),
                const SizedBox(height: 14),
                Row(
                  children: [
                    Expanded(
                      child: FilledButton.icon(
                        key: const Key('remote_more_type'),
                        style: FilledButton.styleFrom(
                          backgroundColor: _keyboardOpen
                              ? sheetCs.primary
                              : sheetTonal,
                          foregroundColor: _keyboardOpen
                              ? sheetCs.onPrimary
                              : sheetCs.onSurface,
                          elevation: 0,
                          padding: const EdgeInsets.symmetric(vertical: 12),
                          shape: const StadiumBorder(),
                        ),
                        onPressed: () {
                          Navigator.pop(ctx);
                          _toggleKeyboardBar();
                        },
                        icon: const Icon(Icons.keyboard_alt_rounded, size: 18),
                        label: const Text('Type'),
                      ),
                    ),
                    const SizedBox(width: 8),
                    Expanded(
                      child: FilledButton.icon(
                        key: const Key('remote_more_menu'),
                        style: FilledButton.styleFrom(
                          backgroundColor: sheetTonal,
                          foregroundColor: sheetCs.onSurface,
                          elevation: 0,
                          padding: const EdgeInsets.symmetric(vertical: 12),
                          shape: const StadiumBorder(),
                        ),
                        onPressed: () {
                          Navigator.pop(ctx);
                          _sendKey('Menu');
                        },
                        onLongPress: () {
                          Navigator.pop(ctx);
                          _sendKey('Menu', longPress: true);
                        },
                        icon: const Icon(Icons.menu_rounded, size: 18),
                        label: const Text('Menu'),
                      ),
                    ),
                    const SizedBox(width: 8),
                    Expanded(
                      child: FilledButton.icon(
                        key: const Key('remote_more_input'),
                        style: FilledButton.styleFrom(
                          backgroundColor: sheetTonal,
                          foregroundColor: sheetCs.onSurface,
                          elevation: 0,
                          padding: const EdgeInsets.symmetric(vertical: 12),
                          shape: const StadiumBorder(),
                        ),
                        onPressed: () {
                          Navigator.pop(ctx);
                          _sendKey('TvInput');
                        },
                        icon: const Icon(Icons.input_rounded, size: 18),
                        label: const Text('Input'),
                      ),
                    ),
                  ],
                ),
                const SizedBox(height: 16),
                _buildNumpad(sheetCs),
              ],
            ),
          ),
        );
      },
    );
  }

  Widget _buildNumpad(ColorScheme cs) {
    final rows = [
      [('1', 'Num1'), ('2', 'Num2'), ('3', 'Num3')],
      [('4', 'Num4'), ('5', 'Num5'), ('6', 'Num6')],
      [('7', 'Num7'), ('8', 'Num8'), ('9', 'Num9')],
      [('Info', 'Info'), ('0', 'Num0'), ('Search', 'Search')],
    ];

    return Container(
      padding: const EdgeInsets.all(10),
      decoration: BoxDecoration(
        color: cs.mediaCardSurface,
        borderRadius: BorderRadius.circular(28),
      ),
      child: Column(
        children: rows
            .map(
              (row) => Padding(
                padding: const EdgeInsets.only(bottom: 8),
                child: Row(
                  children: row
                      .map(
                        (item) => Expanded(
                          child: Padding(
                            padding: const EdgeInsets.symmetric(horizontal: 4),
                            child: FilledButton(
                              style: FilledButton.styleFrom(
                                backgroundColor: cs.surfaceContainerHighest,
                                foregroundColor: cs.onSurface,
                                elevation: 0,
                                padding:
                                    const EdgeInsets.symmetric(vertical: 14),
                                shape: RoundedRectangleBorder(
                                  borderRadius: BorderRadius.circular(18),
                                ),
                              ),
                              onPressed: () => _sendKey(item.$2),
                              child: Text(
                                item.$1,
                                style: const TextStyle(
                                  fontSize: 16,
                                  fontWeight: FontWeight.w800,
                                ),
                              ),
                            ),
                          ),
                        ),
                      )
                      .toList(),
                ),
              ),
            )
            .toList(),
      ),
    );
  }

  void _scheduleMouseFlush() {
    if (_mouseFlushTimer != null) return;
    _flushMouseDeltas();
    _mouseFlushTimer = Timer(const Duration(milliseconds: 8), () {
      _mouseFlushTimer = null;
      _flushMouseDeltas();
    });
  }

  void _flushMouseDeltas() {
    if (_pendingMouseDx.abs() > 0.05 || _pendingMouseDy.abs() > 0.05) {
      _dispatchMessage(
        EcosystemMessage.mouseMove(
          widget.deviceId,
          _pendingMouseDx,
          _pendingMouseDy,
          target: 'tv',
        ),
      );
      _pendingMouseDx = 0;
      _pendingMouseDy = 0;
    }
    if (_pendingMouseScrollDx.abs() > 0.01 ||
        _pendingMouseScrollDy.abs() > 0.01) {
      _dispatchMessage(
        EcosystemMessage.mouseScroll(
          widget.deviceId,
          _pendingMouseScrollDy,
          dx: _pendingMouseScrollDx,
          target: 'tv',
        ),
      );
      _pendingMouseScrollDx = 0;
      _pendingMouseScrollDy = 0;
    }
  }

  void _queueMouseMove(double dx, double dy) {
    _pendingMouseDx += dx * _mouseSensitivity;
    _pendingMouseDy += dy * _mouseSensitivity;
    _scheduleMouseFlush();
  }

  void _queueMouseScroll(double dx, double dy) {
    _pendingMouseScrollDx += -dx * 0.25;
    _pendingMouseScrollDy += -dy * 0.25;
    _scheduleMouseFlush();
  }

  void _sendTvMouseClick(String button, {String state = 'click'}) {
    HapticFeedback.selectionClick();
    _mouseFlushTimer?.cancel();
    _mouseFlushTimer = null;
    _flushMouseDeltas();
    _dispatchMessage(
      EcosystemMessage.mouseClick(
        widget.deviceId,
        button: button,
        state: state,
        target: 'tv',
      ),
    );
  }

  void _handleRemoteLeftTap() {
    if (_mouseLeftDragLocked) {
      _sendTvMouseClick('left', state: 'up');
      setState(() => _mouseLeftDragLocked = false);
    } else {
      _sendTvMouseClick('left');
    }
  }

  void _handleRemoteLeftLongPress() {
    HapticFeedback.heavyImpact();
    _sendTvMouseClick('left', state: 'down');
    setState(() => _mouseLeftDragLocked = true);
  }

  void _hideTvCursor() {
    HapticFeedback.selectionClick();
    _dispatchMessage(
      EcosystemMessage.remotePointer(
        deviceId: widget.deviceId,
        action: 'mouse_hide',
        target: 'tv',
      ),
    );
  }

  void _onMousePadDown(PointerDownEvent event) {
    if (_mousePointers.isEmpty) {
      _mouseGestureStart = DateTime.now();
      _mouseTotalTravel = 0;
      _mouseMaxFingers = 0;
      _mouseScrollPointer = event.pointer;
      setState(() => _mousePadTouching = true);
    }
    _mousePointers[event.pointer] = event.localPosition;
    if (_mousePointers.length > _mouseMaxFingers) {
      _mouseMaxFingers = _mousePointers.length;
    }
  }

  void _onMousePadMove(PointerMoveEvent event) {
    final prev = _mousePointers[event.pointer];
    _mousePointers[event.pointer] = event.localPosition;
    if (prev == null) return;
    final delta = event.localPosition - prev;
    _mouseTotalTravel += delta.distance;

    if (_mousePointers.length >= 2) {
      _mouseScrollPointer ??= event.pointer;
      if (!_mousePointers.containsKey(_mouseScrollPointer)) {
        _mouseScrollPointer = event.pointer;
      }
      if (event.pointer == _mouseScrollPointer) {
        _queueMouseScroll(delta.dx, delta.dy);
      }
    } else if (_mousePointers.length == 1 && _mouseMaxFingers == 1) {
      _queueMouseMove(delta.dx, delta.dy);
    }
  }

  void _onMousePadUpOrCancel(int pointer, {required bool cancelled}) {
    _mousePointers.remove(pointer);
    if (_mouseScrollPointer == pointer) {
      _mouseScrollPointer =
          _mousePointers.isNotEmpty ? _mousePointers.keys.first : null;
    }
    if (_mousePointers.isEmpty) {
      setState(() => _mousePadTouching = false);
      _mouseFlushTimer?.cancel();
      _mouseFlushTimer = null;
      _flushMouseDeltas();
      final start = _mouseGestureStart;
      final elapsedMs =
          start != null ? DateTime.now().difference(start).inMilliseconds : 999;

      if (!cancelled && _mouseTotalTravel < 12.0 && elapsedMs < 240) {
        if (_mouseMaxFingers >= 3) {
          _sendTvMouseClick('middle');
        } else if (_mouseMaxFingers == 2) {
          _sendTvMouseClick('right');
        } else if (_mouseMaxFingers == 1) {
          _handleRemoteLeftTap();
        }
      }
      _mouseGestureStart = null;
      _mouseTotalTravel = 0;
      _mouseMaxFingers = 0;
      _mouseScrollPointer = null;
    }
  }

  Widget _buildDeckModeBar(ColorScheme cs) {
    return Row(
      mainAxisAlignment: MainAxisAlignment.center,
      children: [
        Container(
          padding: const EdgeInsets.all(3),
          decoration: BoxDecoration(
            color: _tonalSurface(cs),
            borderRadius: BorderRadius.circular(999),
          ),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              _deckModeChip(
                key: const Key('remote_mode_dpad'),
                icon: Icons.gamepad_rounded,
                label: 'D-Pad',
                selected: !_mouseMode,
                cs: cs,
                onTap: () {
                  HapticFeedback.selectionClick();
                  setState(() => _mouseMode = false);
                },
              ),
              _deckModeChip(
                key: const Key('remote_mode_mouse'),
                icon: Icons.mouse_rounded,
                label: 'Mouse',
                selected: _mouseMode,
                cs: cs,
                onTap: () {
                  HapticFeedback.selectionClick();
                  setState(() => _mouseMode = true);
                },
              ),
            ],
          ),
        ),
        if (_mouseMode) ...[
          const SizedBox(width: 8),
          ActionChip(
            key: const Key('remote_mouse_hide'),
            avatar: Icon(
              Icons.visibility_off_outlined,
              size: 16,
              color: cs.primary,
            ),
            label: Text(
              'Hide',
              style: TextStyle(
                fontSize: 12,
                fontWeight: FontWeight.w800,
                color: cs.onSurface,
              ),
            ),
            backgroundColor: _tonalSurface(cs),
            side: BorderSide.none,
            shape: const StadiumBorder(),
            onPressed: _hideTvCursor,
          ),
        ],
      ],
    );
  }

  Widget _deckModeChip({
    required Key key,
    required IconData icon,
    required String label,
    required bool selected,
    required ColorScheme cs,
    required VoidCallback onTap,
  }) {
    return AnimatedContainer(
      key: key,
      duration: const Duration(milliseconds: 150),
      curve: Curves.easeOut,
      decoration: BoxDecoration(
        color: selected ? cs.primary : Colors.transparent,
        borderRadius: BorderRadius.circular(999),
      ),
      child: Material(
        color: Colors.transparent,
        borderRadius: BorderRadius.circular(999),
        child: InkWell(
          borderRadius: BorderRadius.circular(999),
          onTap: onTap,
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 6),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                Icon(
                  icon,
                  size: 15,
                  color: selected ? cs.onPrimary : cs.onSurfaceVariant,
                ),
                const SizedBox(width: 6),
                Text(
                  label,
                  style: TextStyle(
                    fontSize: 12,
                    fontWeight: FontWeight.w900,
                    color: selected ? cs.onPrimary : cs.onSurfaceVariant,
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildTvMouseDeck(ColorScheme cs) {
    return Column(
      children: [
        AnimatedContainer(
          duration: const Duration(milliseconds: 150),
          curve: Curves.easeOut,
          height: 196,
          width: double.infinity,
          decoration: BoxDecoration(
            color: cs.mediaCardSurface,
            borderRadius: BorderRadius.circular(28),
            boxShadow: [
              BoxShadow(
                color: (_mousePadTouching ? cs.primary : cs.shadow)
                    .withValues(alpha: _mousePadTouching ? 0.14 : 0.06),
                blurRadius: _mousePadTouching ? 18 : 12,
                offset: const Offset(0, 5),
              ),
            ],
          ),
          child: ClipRRect(
            borderRadius: BorderRadius.circular(28),
            child: Stack(
              children: [
                Positioned.fill(
                  child: Listener(
                    key: const Key('remote_mouse_pad'),
                    behavior: HitTestBehavior.opaque,
                    onPointerDown: _onMousePadDown,
                    onPointerMove: _onMousePadMove,
                    onPointerUp: (e) =>
                        _onMousePadUpOrCancel(e.pointer, cancelled: false),
                    onPointerCancel: (e) =>
                        _onMousePadUpOrCancel(e.pointer, cancelled: true),
                    child: Stack(
                      children: [
                        Positioned.fill(
                          child: CustomPaint(
                            painter: _RemoteDotGridPainter(
                              color: cs.outlineVariant,
                            ),
                          ),
                        ),
                        Center(
                          child: AnimatedOpacity(
                            duration: const Duration(milliseconds: 150),
                            curve: Curves.easeOut,
                            opacity: _mousePadTouching ? 0.25 : 1.0,
                            child: Column(
                              mainAxisSize: MainAxisSize.min,
                              children: [
                                Icon(
                                  Icons.mouse_rounded,
                                  size: 28,
                                  color: cs.primary,
                                ),
                                const SizedBox(height: 6),
                                Text(
                                  'TV Mouse',
                                  style: TextStyle(
                                    fontSize: 18,
                                    fontWeight: FontWeight.w900,
                                    color: cs.onSurface,
                                  ),
                                ),
                                const SizedBox(height: 2),
                                Text(
                                  'Tap = Click · 2 Fingers = Scroll & Right',
                                  style: TextStyle(
                                    fontSize: 12,
                                    fontWeight: FontWeight.w600,
                                    color: cs.onSurfaceVariant,
                                  ),
                                ),
                              ],
                            ),
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
                Positioned(
                  right: 10,
                  top: 16,
                  bottom: 16,
                  width: 22,
                  child: GestureDetector(
                    behavior: HitTestBehavior.opaque,
                    onVerticalDragStart: (_) {
                      HapticFeedback.selectionClick();
                      setState(() => _mousePadTouching = true);
                    },
                    onVerticalDragUpdate: (d) =>
                        _queueMouseScroll(0, d.delta.dy * 1.45),
                    onVerticalDragEnd: (_) {
                      _mouseFlushTimer?.cancel();
                      _mouseFlushTimer = null;
                      _flushMouseDeltas();
                      setState(() => _mousePadTouching = false);
                    },
                    onVerticalDragCancel: () =>
                        setState(() => _mousePadTouching = false),
                    child: Container(
                      decoration: BoxDecoration(
                        color: cs.primaryContainer.withValues(alpha: 0.7),
                        borderRadius: BorderRadius.circular(11),
                      ),
                      child: Center(
                        child: Container(
                          width: 4,
                          height: 44,
                          decoration: BoxDecoration(
                            color: cs.primary,
                            borderRadius: BorderRadius.circular(4),
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              ],
            ),
          ),
        ),
        const SizedBox(height: 10),
        Row(
          children: [
            Expanded(
              child: FilledButton(
                key: const Key('remote_mouse_left'),
                style: FilledButton.styleFrom(
                  backgroundColor: cs.primary,
                  foregroundColor: cs.onPrimary,
                  padding: const EdgeInsets.symmetric(vertical: 14),
                  shape: const RoundedRectangleBorder(
                    borderRadius: BorderRadius.only(
                      topLeft: Radius.circular(28),
                      bottomLeft: Radius.circular(28),
                      topRight: Radius.circular(10),
                      bottomRight: Radius.circular(10),
                    ),
                  ),
                ),
                onPressed: _handleRemoteLeftTap,
                onLongPress: _handleRemoteLeftLongPress,
                child: Text(
                  _mouseLeftDragLocked ? 'Drag (Tap Drop)' : 'Left Click',
                  style: const TextStyle(fontWeight: FontWeight.w900),
                ),
              ),
            ),
            const SizedBox(width: 4),
            Expanded(
              child: FilledButton(
                key: const Key('remote_mouse_right'),
                style: FilledButton.styleFrom(
                  backgroundColor: cs.primaryContainer,
                  foregroundColor: cs.onPrimaryContainer,
                  padding: const EdgeInsets.symmetric(vertical: 14),
                  shape: const RoundedRectangleBorder(
                    borderRadius: BorderRadius.only(
                      topLeft: Radius.circular(10),
                      bottomLeft: Radius.circular(10),
                      topRight: Radius.circular(28),
                      bottomRight: Radius.circular(28),
                    ),
                  ),
                ),
                onPressed: () => _sendTvMouseClick('right'),
                onLongPress: () => _sendTvMouseClick('middle'),
                child: const Text(
                  'Right · Back',
                  style: TextStyle(fontWeight: FontWeight.w900),
                ),
              ),
            ),
          ],
        ),
      ],
    );
  }
}

class _RemoteDotGridPainter extends CustomPainter {
  final Color color;
  const _RemoteDotGridPainter({required this.color});

  @override
  void paint(Canvas canvas, Size size) {
    final paint = Paint()..color = color;
    const step = 22.0;
    for (double x = 14.0; x < size.width - 10; x += step) {
      for (double y = 14.0; y < size.height - 10; y += step) {
        canvas.drawCircle(Offset(x, y), 1.4, paint);
      }
    }
  }

  @override
  bool shouldRepaint(covariant _RemoteDotGridPainter old) => old.color != color;
}

/// Fires immediately on pointer down, then repeats steadily while held until release.
class _HoldRepeatControl extends StatefulWidget {
  final Widget child;
  final VoidCallback onTrigger;
  final String? semanticLabel;
  final BorderRadius borderRadius;
  final Color highlightColor;
  final Duration repeatInterval;

  const _HoldRepeatControl({
    super.key,
    required this.child,
    required this.onTrigger,
    this.semanticLabel,
    this.borderRadius = const BorderRadius.all(Radius.circular(24)),
    this.highlightColor = const Color(0x1FA63B1F),
    this.repeatInterval = const Duration(milliseconds: 105),
  });

  @override
  State<_HoldRepeatControl> createState() => _HoldRepeatControlState();
}

class _HoldRepeatControlState extends State<_HoldRepeatControl> {
  Timer? _delayTimer;
  Timer? _repeatTimer;
  bool _held = false;

  void _startHold() {
    _stopHold();
    setState(() => _held = true);
    widget.onTrigger();
    _delayTimer = Timer(const Duration(milliseconds: 300), () {
      if (!mounted || !_held) return;
      _repeatTimer = Timer.periodic(widget.repeatInterval, (_) {
        if (!mounted || !_held) return;
        HapticFeedback.selectionClick();
        widget.onTrigger();
      });
    });
  }

  void _stopHold({bool updateUi = true}) {
    _delayTimer?.cancel();
    _delayTimer = null;
    _repeatTimer?.cancel();
    _repeatTimer = null;
    if (_held) {
      _held = false;
      if (updateUi && mounted) {
        setState(() {});
      }
    }
  }

  @override
  void dispose() {
    _stopHold(updateUi: false);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return Semantics(
      button: true,
      label: widget.semanticLabel,
      onTap: widget.onTrigger,
      child: Listener(
        behavior: HitTestBehavior.opaque,
        onPointerDown: (_) => _startHold(),
        onPointerUp: (_) => _stopHold(),
        onPointerCancel: (_) => _stopHold(),
        child: AnimatedContainer(
          duration: const Duration(milliseconds: 90),
          curve: Curves.easeOut,
          decoration: BoxDecoration(
            color: _held ? widget.highlightColor : Colors.transparent,
            borderRadius: widget.borderRadius,
          ),
          child: widget.child,
        ),
      ),
    );
  }
}
