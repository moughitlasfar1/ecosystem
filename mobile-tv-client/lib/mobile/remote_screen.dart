import 'dart:async';
import 'dart:convert';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import '../core/clipboard_bridge.dart';
import '../core/protocol.dart';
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

/// Material 3 Expressive Smart TV Remote harmonized with the Warm Terracotta Phone UI.
class RemoteScreen extends StatefulWidget {
  final String deviceId;
  final EcosystemWsClient wsClient;
  final Map<String, dynamic>? tvMedia;
  final void Function(String action, {double? volume})? onControlTvMedia;
  final PlatformBridge? platformBridge;
  final bool pcConnected;
  final void Function(EcosystemMessage msg)? onSendPcVoiceMessage;
  final int openVoiceSeq;
  final String? target;

  const RemoteScreen({
    super.key,
    required this.deviceId,
    required this.wsClient,
    this.tvMedia,
    this.onControlTvMedia,
    this.platformBridge,
    this.pcConnected = false,
    this.onSendPcVoiceMessage,
    this.openVoiceSeq = 0,
    this.target,
  });

  @override
  State<RemoteScreen> createState() => _RemoteScreenState();
}

class _RemoteScreenState extends State<RemoteScreen> {
  static const _storage = FlutterSecureStorage();
  static const _shortcutsKey = 'ecosystem_tv_app_shortcuts_v3';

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
  bool _showNumpad = false;
  double? _draggingVolume;
  bool? _localMuted;
  double? _lastSentVolume;
  double? _pendingThrottledVolume;
  Timer? _volumeThrottleTimer;
  String? _longPressBadge;
  Timer? _longPressBadgeTimer;

  bool _voicePanelOpen = false;
  bool _voiceListening = false;
  String _voiceMicMode = 'auto'; // auto | phone | pc
  String _voiceLang = 'auto'; // auto | ar | fr | en
  String? _localVoiceSessionId;
  String? _voiceError;
  double _voiceRmsDb = -60.0;
  final TextEditingController _voiceQueryCtrl = TextEditingController();
  StreamSubscription<Map<String, dynamic>>? _voiceSub;

  @override
  void initState() {
    super.initState();
    _loadShortcuts();
    _voiceSub =
        widget.platformBridge?.voiceEventStream.listen(_onLocalVoiceEvent);
  }

  @override
  void dispose() {
    _volumeThrottleTimer?.cancel();
    _longPressBadgeTimer?.cancel();
    _voiceSub?.cancel();
    _voiceQueryCtrl.dispose();
    super.dispose();
  }

  @override
  void didUpdateWidget(covariant RemoteScreen oldWidget) {
    super.didUpdateWidget(oldWidget);
    final newVol = widget.tvMedia?['volume'];
    if (_draggingVolume != null && newVol is num) {
      if ((newVol.toDouble() - _draggingVolume!).abs() < 0.02) {
        _draggingVolume = null;
      }
    }
    final oldMuted = oldWidget.tvMedia?['muted'];
    final newMuted = widget.tvMedia?['muted'];
    if (_localMuted != null && oldMuted != newMuted) {
      _localMuted = null;
    }
    if (widget.openVoiceSeq != oldWidget.openVoiceSeq) {
      _openVoiceSearch();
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

  Future<void> _saveShortcuts() async {
    try {
      final raw = jsonEncode(_shortcuts.map((s) => s.toJson()).toList());
      await _storage.write(key: _shortcutsKey, value: raw);
    } catch (_) {}
  }

  void _sendKey(String key, {bool longPress = false}) {
    if (longPress) {
      HapticFeedback.heavyImpact();
      _flashLongPressBadge(key);
    } else {
      HapticFeedback.lightImpact();
    }
    widget.wsClient.send(
      EcosystemMessage.keyAction(widget.deviceId, key, longPress: longPress),
    );
  }

  String get _target =>
      widget.target ?? (widget.tvMedia?['target'] as String?) ?? 'tv';

  void _sendMedia(String action, {double? volume}) {
    HapticFeedback.selectionClick();
    if (widget.onControlTvMedia != null) {
      widget.onControlTvMedia!(action, volume: volume);
      return;
    }
    widget.wsClient.send(
      EcosystemMessage.mediaControl(
        deviceId: widget.deviceId,
        action: action,
        volume: volume,
        target: _target,
      ),
    );
  }

  void _flushThrottledVolume() {
    _volumeThrottleTimer = null;
    if (!mounted) return;
    final pending = _pendingThrottledVolume;
    _pendingThrottledVolume = null;
    if (pending != null) {
      _lastSentVolume = pending;
      _sendMedia('set_volume', volume: pending);
      _volumeThrottleTimer =
          Timer(const Duration(milliseconds: 100), _flushThrottledVolume);
    }
  }

  void _onSmartVolumeChanged(double v) {
    final clamped = v.clamp(0.0, 1.0);
    setState(() => _draggingVolume = clamped);
    if (_volumeThrottleTimer != null && _volumeThrottleTimer!.isActive) {
      _pendingThrottledVolume = clamped;
      return;
    }
    _pendingThrottledVolume = null;
    _lastSentVolume = clamped;
    _sendMedia('set_volume', volume: clamped);
    _volumeThrottleTimer =
        Timer(const Duration(milliseconds: 100), _flushThrottledVolume);
  }

  void _onSmartVolumeChangeEnd(double v) {
    final clamped = v.clamp(0.0, 1.0);
    _volumeThrottleTimer?.cancel();
    _volumeThrottleTimer = null;
    final hadPending = _pendingThrottledVolume != null;
    _pendingThrottledVolume = null;
    if (hadPending ||
        _lastSentVolume == null ||
        (_lastSentVolume! - clamped).abs() > 0.001) {
      _lastSentVolume = clamped;
      _sendMedia('set_volume', volume: clamped);
    }
    setState(() => _draggingVolume = clamped);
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

    // When initiated on the Phone UI (`auto` or `phone`), the user is holding their Phone mic.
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
    final pkg = widget.tvMedia?['package_name'] as String?;
    widget.wsClient.send(
      EcosystemMessage.tvVoiceSearch(
        deviceId: widget.deviceId,
        action: 'submit',
        query: clean,
        micSource: micSource ?? (_voiceMicMode == 'auto' ? 'phone' : _voiceMicMode),
        appHint: pkg,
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
    widget.wsClient.send(
      EcosystemMessage.launchApp(
        widget.deviceId,
        app.packageName,
        appName: app.name,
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
    final name = nameCtrl.text.trim();
    final pkg = pkgCtrl.text.trim();
    if (name.isEmpty || pkg.isEmpty) return;

    setState(() {
      _shortcuts.add(_AppShortcut(
        name: name,
        packageName: pkg,
        bgValue: 0xFFFFDBD0,
        fgValue: 0xFF3A0B00,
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

  @override
  Widget build(BuildContext context) {
    return SingleChildScrollView(
      padding: const EdgeInsets.only(bottom: 8),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          // Tonal Expressive Favorite Apps Strip
          SizedBox(
            height: 44,
            child: ListView.separated(
              scrollDirection: Axis.horizontal,
              itemCount: _shortcuts.length + 1,
              separatorBuilder: (_, __) => const SizedBox(width: 8),
              itemBuilder: (_, i) {
                if (i == _shortcuts.length) {
                  return ActionChip(
                    avatar: const Icon(Icons.add_rounded, size: 18, color: Color(0xFFA63B1F)),
                    label: const Text(
                      'Add',
                      style: TextStyle(fontWeight: FontWeight.w800, color: Color(0xFF3A0B00)),
                    ),
                    backgroundColor: Colors.white,
                    side: BorderSide.none,
                    shape: const StadiumBorder(),
                    onPressed: _addCustomShortcut,
                  );
                }
                final app = _shortcuts[i];
                return GestureDetector(
                  onLongPress: () => _removeShortcut(i),
                  child: FilledButton(
                    style: FilledButton.styleFrom(
                      backgroundColor: Color(app.bgValue),
                      foregroundColor: Color(app.fgValue),
                      elevation: 0,
                      padding: const EdgeInsets.symmetric(horizontal: 18),
                      shape: const StadiumBorder(),
                      textStyle: const TextStyle(
                        fontWeight: FontWeight.w800,
                        fontSize: 14,
                      ),
                    ),
                    onPressed: () => _launchApp(app),
                    child: Text(app.name),
                  ),
                );
              },
            ),
          ),

          const SizedBox(height: 12),

          if (_voicePanelOpen) ...[
            _buildVoiceSearchPanel(),
            const SizedBox(height: 12),
          ],

          if (widget.tvMedia != null &&
              ((widget.tvMedia!['status'] as String?) ?? 'stopped') !=
                  'stopped' &&
              (((widget.tvMedia!['title'] as String?) ?? '').isNotEmpty)) ...[
            _buildTvMediaCard(widget.tvMedia!),
            const SizedBox(height: 10),
          ] else if (!_voicePanelOpen)
            const SizedBox(height: 4),

          _buildSmartVolumeBar(),
          const SizedBox(height: 14),

          // Expressive Top Pills: Power, Voice, Menu, Input
          Row(
            mainAxisAlignment: MainAxisAlignment.spaceEvenly,
            children: [
              _circlePill(
                icon: Icons.power_settings_new_rounded,
                label: 'Power',
                bg: const Color(0xFFA63B1F),
                fg: Colors.white,
                onTap: () => _sendKey('Power'),
                onLongPress: () => _sendKey('Power', longPress: true),
              ),
              _circlePill(
                icon: Icons.mic_rounded,
                label: 'Voice',
                bg: _voicePanelOpen
                    ? const Color(0xFF2B1710)
                    : const Color(0xFFFFDBD0),
                fg: _voicePanelOpen
                    ? const Color(0xFFFFDBD0)
                    : const Color(0xFF3A0B00),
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
                icon: Icons.menu_rounded,
                label: 'Menu',
                bg: Colors.white,
                fg: const Color(0xFF3A0B00),
                onTap: () => _sendKey('Menu'),
                onLongPress: () => _sendKey('Menu', longPress: true),
              ),
              _circlePill(
                icon: Icons.input_rounded,
                label: 'Input',
                bg: Colors.white,
                fg: const Color(0xFF3A0B00),
                onTap: () => _sendKey('TvInput'),
              ),
            ],
          ),

          const SizedBox(height: 18),

          // Sculpted Main Deck: Expressive Circular D-Pad (+ TV Channel Rocker when targeting TV)
          if (_target == 'tv')
            Row(
              mainAxisAlignment: MainAxisAlignment.spaceEvenly,
              crossAxisAlignment: CrossAxisAlignment.center,
              children: [
                _buildExpressiveDpad(),
                _rocker(
                  label: 'CH',
                  topIcon: Icons.keyboard_arrow_up_rounded,
                  bottomIcon: Icons.keyboard_arrow_down_rounded,
                  onTop: () => _sendKey('ChannelUp'),
                  onBottom: () => _sendKey('ChannelDown'),
                  topTooltip: 'Channel Up',
                  bottomTooltip: 'Channel Down',
                ),
              ],
            )
          else
            Center(child: _buildExpressiveDpad()),

          const SizedBox(height: 8),
          Center(
            child: AnimatedSwitcher(
              duration: const Duration(milliseconds: 180),
              child: _longPressBadge != null
                  ? Container(
                      key: ValueKey(_longPressBadge),
                      padding: const EdgeInsets.symmetric(
                          horizontal: 12, vertical: 4),
                      decoration: BoxDecoration(
                        color: const Color(0xFF2B1710),
                        borderRadius: BorderRadius.circular(999),
                      ),
                      child: Text(
                        _longPressBadge!,
                        style: const TextStyle(
                          fontSize: 11,
                          fontWeight: FontWeight.w800,
                          color: Color(0xFFFFDBD0),
                        ),
                      ),
                    )
                  : const Text(
                      'Hold arrows / Volume to repeat · Long-press OK / Home / Power',
                      key: ValueKey('hint'),
                      style: TextStyle(
                        fontSize: 11,
                        fontWeight: FontWeight.w600,
                        color: Color(0xFF7B574B),
                      ),
                    ),
            ),
          ),

          const SizedBox(height: 14),

          // Asymmetric Expressive Navigation Pills
          Row(
            children: [
              Expanded(
                child: FilledButton.icon(
                  style: FilledButton.styleFrom(
                    backgroundColor: Colors.white,
                    foregroundColor: const Color(0xFF3A0B00),
                    padding: const EdgeInsets.symmetric(vertical: 15),
                    shape: const RoundedRectangleBorder(
                      borderRadius: BorderRadius.horizontal(
                        left: Radius.circular(28),
                        right: Radius.circular(12),
                      ),
                    ),
                  ),
                  onPressed: () => _sendKey('Back'),
                  onLongPress: () => _sendKey('Back', longPress: true),
                  icon: const Icon(Icons.arrow_back_rounded, size: 20),
                  label: const Text('Back'),
                ),
              ),
              const SizedBox(width: 4),
              Expanded(
                child: FilledButton.icon(
                  style: FilledButton.styleFrom(
                    backgroundColor: const Color(0xFFFFDBD0),
                    foregroundColor: const Color(0xFF3A0B00),
                    padding: const EdgeInsets.symmetric(vertical: 15),
                    shape: RoundedRectangleBorder(
                      borderRadius: BorderRadius.circular(12),
                    ),
                  ),
                  onPressed: () => _sendKey('Home'),
                  onLongPress: () => _sendKey('Home', longPress: true),
                  icon: const Icon(Icons.home_rounded, size: 20),
                  label: const Text('Home'),
                ),
              ),
              const SizedBox(width: 4),
              Expanded(
                child: FilledButton(
                  style: FilledButton.styleFrom(
                    backgroundColor: _showNumpad
                        ? const Color(0xFFA63B1F)
                        : Colors.white,
                    foregroundColor: _showNumpad
                        ? Colors.white
                        : const Color(0xFF3A0B00),
                    padding: const EdgeInsets.symmetric(vertical: 15),
                    shape: const RoundedRectangleBorder(
                      borderRadius: BorderRadius.horizontal(
                        left: Radius.circular(12),
                        right: Radius.circular(28),
                      ),
                    ),
                  ),
                  onPressed: () {
                    HapticFeedback.selectionClick();
                    setState(() => _showNumpad = !_showNumpad);
                  },
                  child: const Text('123'),
                ),
              ),
            ],
          ),

          const SizedBox(height: 12),

          // Sculpted Media Transport Bar
          Container(
            padding: const EdgeInsets.symmetric(vertical: 8, horizontal: 10),
            decoration: BoxDecoration(
              color: Colors.white,
              borderRadius: BorderRadius.circular(32),
            ),
            child: Row(
              mainAxisAlignment: MainAxisAlignment.spaceEvenly,
              children: [
                IconButton(
                  color: const Color(0xFF3A0B00),
                  onPressed: () => _sendKey('MediaPrev'),
                  icon: const Icon(Icons.skip_previous_rounded),
                ),
                _HoldRepeatControl(
                  semanticLabel: 'Rewind',
                  onTrigger: () => _sendKey('MediaRewind'),
                  borderRadius: BorderRadius.circular(24),
                  child: const Padding(
                    padding: EdgeInsets.all(10),
                    child: Icon(Icons.fast_rewind_rounded,
                        color: Color(0xFF3A0B00)),
                  ),
                ),
                FilledButton(
                  onPressed: () => _sendKey('MediaPlayPause'),
                  onLongPress: () =>
                      _sendKey('MediaPlayPause', longPress: true),
                  style: FilledButton.styleFrom(
                    backgroundColor: const Color(0xFFA63B1F),
                    foregroundColor: Colors.white,
                    shape: const CircleBorder(),
                    padding: const EdgeInsets.all(15),
                  ),
                  child: const Icon(Icons.play_arrow_rounded, size: 28),
                ),
                _HoldRepeatControl(
                  semanticLabel: 'Fast Forward',
                  onTrigger: () => _sendKey('MediaFastForward'),
                  borderRadius: BorderRadius.circular(24),
                  child: const Padding(
                    padding: EdgeInsets.all(10),
                    child: Icon(Icons.fast_forward_rounded,
                        color: Color(0xFF3A0B00)),
                  ),
                ),
                IconButton(
                  color: const Color(0xFF3A0B00),
                  onPressed: () => _sendKey('MediaStop'),
                  icon: const Icon(Icons.stop_rounded),
                ),
              ],
            ),
          ),

          AnimatedCrossFade(
            duration: const Duration(milliseconds: 200),
            crossFadeState: _showNumpad
                ? CrossFadeState.showSecond
                : CrossFadeState.showFirst,
            firstChild: const SizedBox.shrink(),
            secondChild: Padding(
              padding: const EdgeInsets.only(top: 12),
              child: _buildNumpad(),
            ),
          ),
        ],
      ),
    );
  }

  Widget _circlePill({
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
          color: bg,
          shape: const CircleBorder(),
          child: InkWell(
            customBorder: const CircleBorder(),
            onTap: onTap,
            onLongPress: onLongPress,
            child: Padding(
              padding: const EdgeInsets.all(14),
              child: Icon(icon, color: fg, size: 22),
            ),
          ),
        ),
        const SizedBox(height: 5),
        Text(
          label,
          style: const TextStyle(
            fontSize: 11,
            fontWeight: FontWeight.w700,
            color: Color(0xFF6B4A3F),
          ),
        ),
      ],
    );
  }

  Widget _rocker({
    required String label,
    required IconData topIcon,
    required IconData bottomIcon,
    required VoidCallback onTop,
    required VoidCallback onBottom,
    String? topTooltip,
    String? bottomTooltip,
  }) {
    return Container(
      width: 60,
      padding: const EdgeInsets.symmetric(vertical: 8),
      decoration: BoxDecoration(
        color: Colors.white,
        borderRadius: BorderRadius.circular(999),
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          _HoldRepeatControl(
            semanticLabel: topTooltip ?? '$label Up',
            onTrigger: onTop,
            borderRadius: BorderRadius.circular(24),
            child: Padding(
              padding: const EdgeInsets.all(10),
              child: Icon(topIcon, size: 28, color: const Color(0xFF3A0B00)),
            ),
          ),
          Padding(
            padding: const EdgeInsets.symmetric(vertical: 6),
            child: Text(
              label,
              style: const TextStyle(
                fontSize: 11,
                fontWeight: FontWeight.w800,
                color: Color(0xFFA63B1F),
              ),
            ),
          ),
          _HoldRepeatControl(
            semanticLabel: bottomTooltip ?? '$label Down',
            onTrigger: onBottom,
            borderRadius: BorderRadius.circular(24),
            child: Padding(
              padding: const EdgeInsets.all(10),
              child: Icon(bottomIcon, size: 28, color: const Color(0xFF3A0B00)),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildExpressiveDpad() {
    return Container(
      width: 196,
      height: 196,
      decoration: BoxDecoration(
        shape: BoxShape.circle,
        color: Colors.white,
        boxShadow: [
          BoxShadow(
            color: const Color(0xFFA63B1F).withValues(alpha: 0.08),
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
              onTrigger: () => _sendKey('DpadUp'),
              borderRadius: BorderRadius.circular(28),
              child: const Padding(
                padding: EdgeInsets.all(8),
                child: Icon(
                  Icons.keyboard_arrow_up_rounded,
                  size: 34,
                  color: Color(0xFF3A0B00),
                ),
              ),
            ),
          ),
          Positioned(
            bottom: 4,
            child: _HoldRepeatControl(
              semanticLabel: 'D-pad Down',
              onTrigger: () => _sendKey('DpadDown'),
              borderRadius: BorderRadius.circular(28),
              child: const Padding(
                padding: EdgeInsets.all(8),
                child: Icon(
                  Icons.keyboard_arrow_down_rounded,
                  size: 34,
                  color: Color(0xFF3A0B00),
                ),
              ),
            ),
          ),
          Positioned(
            left: 4,
            child: _HoldRepeatControl(
              semanticLabel: 'D-pad Left',
              onTrigger: () => _sendKey('DpadLeft'),
              borderRadius: BorderRadius.circular(28),
              child: const Padding(
                padding: EdgeInsets.all(8),
                child: Icon(
                  Icons.keyboard_arrow_left_rounded,
                  size: 34,
                  color: Color(0xFF3A0B00),
                ),
              ),
            ),
          ),
          Positioned(
            right: 4,
            child: _HoldRepeatControl(
              semanticLabel: 'D-pad Right',
              onTrigger: () => _sendKey('DpadRight'),
              borderRadius: BorderRadius.circular(28),
              child: const Padding(
                padding: EdgeInsets.all(8),
                child: Icon(
                  Icons.keyboard_arrow_right_rounded,
                  size: 34,
                  color: Color(0xFF3A0B00),
                ),
              ),
            ),
          ),
          SizedBox(
            width: 76,
            height: 76,
            child: FilledButton(
              style: FilledButton.styleFrom(
                backgroundColor: const Color(0xFFA63B1F),
                foregroundColor: Colors.white,
                shape: const CircleBorder(),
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

  Widget _buildVoiceSearchPanel() {
    final qText = _voiceQueryCtrl.text;
    final normLevel = ((_voiceRmsDb + 58.0) / 48.0).clamp(0.0, 1.0);
    return Container(
      padding: const EdgeInsets.fromLTRB(16, 14, 16, 14),
      decoration: BoxDecoration(
        color: const Color(0xFF2B1710),
        borderRadius: BorderRadius.circular(26),
        border: Border.all(
          color: _voiceListening
              ? const Color(0xFFA63B1F)
              : const Color(0xFF4B2E24),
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
                      ? Color.lerp(const Color(0xFFA63B1F),
                          const Color(0xFFFFDBD0), normLevel * 0.45)
                      : const Color(0xFF4B2E24),
                ),
                child: Icon(
                  _voiceListening ? Icons.graphic_eq_rounded : Icons.mic_rounded,
                  color: Colors.white,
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
                      style: const TextStyle(
                        fontSize: 14,
                        fontWeight: FontWeight.w800,
                        color: Color(0xFFFFF8F5),
                      ),
                    ),
                    Text(
                      _voiceMicMode == 'auto'
                          ? 'Closest mic active · searches current TV app'
                          : 'Mic: ${_voiceMicMode.toUpperCase()}',
                      style: const TextStyle(
                        fontSize: 11,
                        fontWeight: FontWeight.w600,
                        color: Color(0xFFE6BFB3),
                      ),
                    ),
                  ],
                ),
              ),
              IconButton(
                tooltip: 'Close Voice Search',
                visualDensity: VisualDensity.compact,
                color: const Color(0xFFFFDBD0),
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
                          ? const Color(0xFF3A0B00)
                          : const Color(0xFFFFDBD0),
                    ),
                  ),
                  selected: _voiceMicMode == m.$1,
                  selectedColor: const Color(0xFFFFDBD0),
                  backgroundColor: const Color(0xFF3F231A),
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
                            ? Colors.white
                            : const Color(0xFFE6BFB3),
                      ),
                    ),
                    selected: _voiceLang == l.$1,
                    selectedColor: const Color(0xFFA63B1F),
                    backgroundColor: const Color(0xFF3F231A),
                    side: BorderSide.none,
                    visualDensity: VisualDensity.compact,
                    onSelected: (_) => setState(() => _voiceLang = l.$1),
                  ),
                ),
            ],
          ),
          if (_voiceError != null) ...[
            const SizedBox(height: 8),
            Text(
              _voiceError!,
              style: const TextStyle(
                fontSize: 12,
                fontWeight: FontWeight.w700,
                color: Color(0xFFFFB4A2),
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
                  style: const TextStyle(
                    color: Color(0xFFFFF8F5),
                    fontSize: 14,
                    fontWeight: FontWeight.w700,
                  ),
                  decoration: InputDecoration(
                    hintText: 'Say or type what to search on TV...',
                    hintStyle: const TextStyle(
                      color: Color(0xFFB58E82),
                      fontSize: 13,
                    ),
                    filled: true,
                    fillColor: const Color(0xFF3F231A),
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
                  backgroundColor: _voiceListening
                      ? const Color(0xFFA63B1F)
                      : const Color(0xFFFFDBD0),
                  foregroundColor: _voiceListening
                      ? Colors.white
                      : const Color(0xFF3A0B00),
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
                  backgroundColor: const Color(0xFFFFDBD0),
                  foregroundColor: const Color(0xFF3A0B00),
                  disabledBackgroundColor: const Color(0xFF4B2E24),
                  disabledForegroundColor: const Color(0xFF9C7B70),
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

  Widget _buildSmartVolumeBar() {
    final media = widget.tvMedia;
    final serverMuted = media?['muted'] == true;
    final effectiveMuted = _localMuted ?? serverMuted;
    final rawVol = (media?['volume'] as num?)?.toDouble();
    final displayVol = _draggingVolume ?? rawVol;
    final sliderVal = (displayVol ?? 0.0).clamp(0.0, 1.0);
    final pctLabel =
        displayVol != null ? '${(displayVol.clamp(0.0, 1.0) * 100).round()}%' : '--%';

    return Container(
      key: const Key('smart_volume_bar'),
      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
      decoration: BoxDecoration(
        color: Colors.white,
        borderRadius: BorderRadius.circular(24),
        boxShadow: [
          BoxShadow(
            color: const Color(0xFF3A0B00).withValues(alpha: 0.06),
            blurRadius: 12,
            offset: const Offset(0, 4),
          ),
        ],
      ),
      child: Row(
        children: [
          Material(
            color: effectiveMuted
                ? const Color(0xFFA63B1F)
                : const Color(0xFFFFF1EC),
            shape: const CircleBorder(),
            child: InkWell(
              key: const Key('smart_vol_mute'),
              customBorder: const CircleBorder(),
              onTap: () {
                setState(() => _localMuted = !effectiveMuted);
                _sendMedia('volume_mute');
              },
              child: Padding(
                padding: const EdgeInsets.all(10),
                child: Icon(
                  effectiveMuted
                      ? Icons.volume_off_rounded
                      : Icons.volume_up_rounded,
                  size: 20,
                  color: effectiveMuted
                      ? Colors.white
                      : const Color(0xFF3A0B00),
                ),
              ),
            ),
          ),
          const SizedBox(width: 6),
          _SmartVolumeStepButton(
            buttonKey: const Key('smart_vol_down'),
            semanticLabel: 'Volume Step Down',
            icon: Icons.remove_rounded,
            onStep: () => _sendMedia('volume_down'),
          ),
          Expanded(
            child: SliderTheme(
              data: SliderTheme.of(context).copyWith(
                activeTrackColor: const Color(0xFFA63B1F),
                inactiveTrackColor: const Color(0xFFFFDBD0),
                thumbColor: const Color(0xFF3A0B00),
                overlayColor: const Color(0x22A63B1F),
                trackHeight: 4,
                thumbShape:
                    const RoundSliderThumbShape(enabledThumbRadius: 8),
              ),
              child: Slider(
                key: const Key('smart_vol_slider'),
                value: sliderVal,
                onChanged: _onSmartVolumeChanged,
                onChangeEnd: _onSmartVolumeChangeEnd,
              ),
            ),
          ),
          _SmartVolumeStepButton(
            buttonKey: const Key('smart_vol_up'),
            semanticLabel: 'Volume Step Up',
            icon: Icons.add_rounded,
            onStep: () => _sendMedia('volume_up'),
          ),
          const SizedBox(width: 6),
          SizedBox(
            width: 38,
            child: Text(
              pctLabel,
              key: const Key('smart_vol_label'),
              textAlign: TextAlign.end,
              style: const TextStyle(
                fontSize: 12,
                fontWeight: FontWeight.w800,
                color: Color(0xFF3A0B00),
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildTvMediaCard(Map<String, dynamic> media) {
    final status = (media['status'] as String?) ?? 'stopped';
    final player = (media['player'] as String?) ?? 'Android TV';
    final title = (media['title'] as String?) ?? '';
    final artist = (media['artist'] as String?) ?? '';
    final album = (media['album'] as String?) ?? '';
    final posStr = _formatPosMs((media['position_ms'] as num?)?.toInt());
    final active = status != 'stopped' && title.isNotEmpty;
    final playing = status == 'playing';

    final subtitleParts = <String>[
      if (artist.isNotEmpty) artist,
      if (album.isNotEmpty) album,
    ];

    return Container(
      padding: const EdgeInsets.fromLTRB(16, 14, 16, 12),
      decoration: BoxDecoration(
        color: const Color(0xFF2B1710),
        borderRadius: BorderRadius.circular(26),
        boxShadow: [
          BoxShadow(
            color: const Color(0xFF2B1710).withValues(alpha: 0.14),
            blurRadius: 16,
            offset: const Offset(0, 6),
          ),
        ],
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (active) ...[
            Row(
              children: [
                Container(
                  padding:
                      const EdgeInsets.symmetric(horizontal: 8, vertical: 3),
                  decoration: BoxDecoration(
                    color: playing
                        ? const Color(0xFFA63B1F)
                        : const Color(0xFF4B2E24),
                    borderRadius: BorderRadius.circular(999),
                  ),
                  child: Text(
                    playing ? 'PLAYING' : 'PAUSED',
                    style: const TextStyle(
                      fontSize: 10,
                      fontWeight: FontWeight.w900,
                      letterSpacing: 0.5,
                      color: Colors.white,
                    ),
                  ),
                ),
                const SizedBox(width: 8),
                Expanded(
                  child: Text(
                    posStr.isNotEmpty ? '$player · $posStr' : player,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(
                      fontSize: 12,
                      fontWeight: FontWeight.w700,
                      color: Color(0xFFFFDBD0),
                    ),
                  ),
                ),
              ],
            ),
            const SizedBox(height: 8),
            Text(
              title,
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
              textDirection:
                  _looksRtl(title) ? TextDirection.rtl : TextDirection.ltr,
              style: const TextStyle(
                fontSize: 15,
                fontWeight: FontWeight.w800,
                height: 1.25,
                color: Color(0xFFFFF8F5),
              ),
            ),
            if (subtitleParts.isNotEmpty) ...[
              const SizedBox(height: 3),
              Text(
                subtitleParts.join(' · '),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                textDirection: _looksRtl(subtitleParts.first)
                    ? TextDirection.rtl
                    : TextDirection.ltr,
                style: const TextStyle(
                  fontSize: 12,
                  fontWeight: FontWeight.w600,
                  color: Color(0xFFE6BFB3),
                ),
              ),
            ],
            const SizedBox(height: 10),
            Row(
              mainAxisAlignment: MainAxisAlignment.spaceBetween,
              children: [
                IconButton(
                  tooltip: 'Previous',
                  visualDensity: VisualDensity.compact,
                  color: const Color(0xFFFFDBD0),
                  onPressed: () => _sendMedia('previous'),
                  icon: const Icon(Icons.skip_previous_rounded),
                ),
                _HoldRepeatControl(
                  semanticLabel: 'TV Rewind',
                  onTrigger: () => _sendMedia('rewind'),
                  highlightColor: const Color(0x33FFCDBD),
                  borderRadius: BorderRadius.circular(20),
                  child: const Padding(
                    padding: EdgeInsets.all(8),
                    child: Icon(Icons.fast_rewind_rounded,
                        color: Color(0xFFFFDBD0)),
                  ),
                ),
                FilledButton(
                  onPressed: () => _sendMedia('play_pause'),
                  style: FilledButton.styleFrom(
                    backgroundColor: const Color(0xFFFFDBD0),
                    foregroundColor: const Color(0xFF3A0B00),
                    shape: const CircleBorder(),
                    padding: const EdgeInsets.all(12),
                  ),
                  child: Icon(
                    playing ? Icons.pause_rounded : Icons.play_arrow_rounded,
                    size: 24,
                  ),
                ),
                _HoldRepeatControl(
                  semanticLabel: 'TV Fast Forward',
                  onTrigger: () => _sendMedia('fast_forward'),
                  highlightColor: const Color(0x33FFCDBD),
                  borderRadius: BorderRadius.circular(20),
                  child: const Padding(
                    padding: EdgeInsets.all(8),
                    child: Icon(Icons.fast_forward_rounded,
                        color: Color(0xFFFFDBD0)),
                  ),
                ),
                IconButton(
                  tooltip: 'Next',
                  visualDensity: VisualDensity.compact,
                  color: const Color(0xFFFFDBD0),
                  onPressed: () => _sendMedia('next'),
                  icon: const Icon(Icons.skip_next_rounded),
                ),
                IconButton(
                  tooltip: 'Stop',
                  visualDensity: VisualDensity.compact,
                  color: const Color(0xFFE6BFB3),
                  onPressed: () => _sendMedia('stop'),
                  icon: const Icon(Icons.stop_rounded),
                ),
              ],
            ),
          ],
        ],
      ),
    );
  }

  Widget _buildNumpad() {
    final rows = [
      [('1', 'Num1'), ('2', 'Num2'), ('3', 'Num3')],
      [('4', 'Num4'), ('5', 'Num5'), ('6', 'Num6')],
      [('7', 'Num7'), ('8', 'Num8'), ('9', 'Num9')],
      [('Info', 'Info'), ('0', 'Num0'), ('Search', 'Search')],
    ];

    return Container(
      padding: const EdgeInsets.all(10),
      decoration: BoxDecoration(
        color: Colors.white,
        borderRadius: BorderRadius.circular(30),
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
                                backgroundColor: const Color(0xFFFFF1EC),
                                foregroundColor: const Color(0xFF3A0B00),
                                padding: const EdgeInsets.symmetric(vertical: 14),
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
}

/// Fires immediately on pointer down, then repeats steadily while held until release.
class _HoldRepeatControl extends StatefulWidget {
  final Widget child;
  final VoidCallback onTrigger;
  final String? semanticLabel;
  final BorderRadius borderRadius;
  final Color highlightColor;

  const _HoldRepeatControl({
    required this.child,
    required this.onTrigger,
    this.semanticLabel,
    this.borderRadius = const BorderRadius.all(Radius.circular(24)),
    this.highlightColor = const Color(0x1FA63B1F),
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
      _repeatTimer = Timer.periodic(const Duration(milliseconds: 105), (_) {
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

class _SmartVolumeStepButton extends StatefulWidget {
  final Key buttonKey;
  final String semanticLabel;
  final IconData icon;
  final VoidCallback onStep;

  const _SmartVolumeStepButton({
    required this.buttonKey,
    required this.semanticLabel,
    required this.icon,
    required this.onStep,
  });

  @override
  State<_SmartVolumeStepButton> createState() => _SmartVolumeStepButtonState();
}

class _SmartVolumeStepButtonState extends State<_SmartVolumeStepButton> {
  Timer? _longPressTimer;

  void _stopRepeat() {
    _longPressTimer?.cancel();
    _longPressTimer = null;
  }

  @override
  void dispose() {
    _stopRepeat();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return Semantics(
      button: true,
      label: widget.semanticLabel,
      child: Material(
        color: const Color(0xFFFFF1EC),
        shape: const CircleBorder(),
        child: GestureDetector(
          key: widget.buttonKey,
          behavior: HitTestBehavior.opaque,
          onTap: widget.onStep,
          onLongPressStart: (_) {
            _stopRepeat();
            widget.onStep();
            _longPressTimer = Timer.periodic(
              const Duration(milliseconds: 120),
              (_) {
                if (!mounted) return;
                HapticFeedback.selectionClick();
                widget.onStep();
              },
            );
          },
          onLongPressEnd: (_) => _stopRepeat(),
          onLongPressCancel: _stopRepeat,
          child: Padding(
            padding: const EdgeInsets.all(8),
            child: Icon(
              widget.icon,
              size: 18,
              color: const Color(0xFF3A0B00),
            ),
          ),
        ),
      ),
    );
  }
}
