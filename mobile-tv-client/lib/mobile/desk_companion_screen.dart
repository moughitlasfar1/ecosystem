import 'dart:async';
import 'dart:convert';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../core/protocol.dart';
import '../core/theme_manager.dart';
import '../core/ws_client.dart';

class DeskAppItem {
  final String desktopId;
  final String name;
  final String? execHint;
  final String? iconB64;
  final String? categories;

  const DeskAppItem({
    required this.desktopId,
    required this.name,
    this.execHint,
    this.iconB64,
    this.categories,
  });

  factory DeskAppItem.fromJson(Map<String, dynamic> json) => DeskAppItem(
        desktopId: (json['desktop_id'] as String?) ?? '',
        name: (json['name'] as String?) ?? '',
        execHint: json['exec_hint'] as String?,
        iconB64: json['icon_b64'] as String?,
        categories: json['categories'] as String?,
      );

  Map<String, dynamic> toPinnedJson() => {
        'desktop_id': desktopId,
        'name': name,
        if (execHint != null) 'exec_hint': execHint,
      };
}

class _SignatureStroke {
  static const double strokeWidth = 3.2;
  final List<Offset> points;
  final Color color;

  _SignatureStroke({
    required this.points,
    required this.color,
  });
}

class _SignaturePainter extends CustomPainter {
  final List<_SignatureStroke> strokes;
  const _SignaturePainter({required this.strokes});

  @override
  void paint(Canvas canvas, Size size) {
    for (final stroke in strokes) {
      if (stroke.points.isEmpty) continue;
      final paint = Paint()
        ..color = stroke.color
        ..strokeCap = StrokeCap.round
        ..strokeJoin = StrokeJoin.round
        ..style = PaintingStyle.stroke
        ..strokeWidth = _SignatureStroke.strokeWidth;
      if (stroke.points.length == 1) {
        canvas.drawCircle(
          stroke.points.first,
          _SignatureStroke.strokeWidth / 2,
          Paint()..color = stroke.color,
        );
        continue;
      }
      final path = Path()..moveTo(stroke.points.first.dx, stroke.points.first.dy);
      for (var i = 1; i < stroke.points.length - 1; i++) {
        final cur = stroke.points[i];
        final next = stroke.points[i + 1];
        final mid = Offset((cur.dx + next.dx) / 2, (cur.dy + next.dy) / 2);
        path.quadraticBezierTo(cur.dx, cur.dy, mid.dx, mid.dy);
      }
      path.lineTo(stroke.points.last.dx, stroke.points.last.dy);
      canvas.drawPath(path, paint);
    }
  }

  @override
  bool shouldRepaint(covariant _SignaturePainter oldDelegate) => true;
}

/// Native Flutter Desk Companion inspired by WinDock, styled with Ecosystem's
/// Material 3 Expressive theme and running exclusively over the existing Ed25519 AEAD session.
class DeskCompanionScreen extends StatefulWidget {
  final String deviceId;
  final EcosystemWsClient pcWs;
  final bool pcConnected;
  final Map<String, dynamic>? pcMedia;
  final void Function(String action, {double? volume})? onControlPcMedia;
  final Future<bool> Function(EcosystemMessage msg, {required String target})?
      onSendMessage;
  final Stream<List<DeskAppItem>>? appsStream;
  final Stream<Map<String, dynamic>>? captureResultStream;
  final List<DeskAppItem> initialApps;
  final bool initialRecording;
  final Future<Uint8List?> Function(List<List<Offset>> strokes, Color color, Size size)?
      signatureEncoderOverride;

  const DeskCompanionScreen({
    super.key,
    required this.deviceId,
    required this.pcWs,
    this.pcConnected = false,
    this.pcMedia,
    this.onControlPcMedia,
    this.onSendMessage,
    this.appsStream,
    this.captureResultStream,
    this.initialApps = const [],
    this.initialRecording = false,
    this.signatureEncoderOverride,
  });

  @override
  State<DeskCompanionScreen> createState() => _DeskCompanionScreenState();
}

class _DeskCompanionScreenState extends State<DeskCompanionScreen> {
  static const _pinnedPrefsKey = 'ecosystem_desk_pinned_apps_v1';

  int _inputTab = 0; // 0 = Touchpad, 1 = Keyboard, 2 = Signature
  bool _loadingApps = false;
  bool _recording = false;
  bool _dragLocked = false;
  double _sensitivity = 1.8;
  String? _statusToast;
  Timer? _statusTimer;

  List<DeskAppItem> _availableApps = [];
  List<DeskAppItem> _pinnedApps = [];
  final Map<String, Uint8List> _decodedIcons = {};

  final TextEditingController _kbCtrl = TextEditingController();
  final FocusNode _kbFocus = FocusNode();

  // Touchpad coalescing + heartbeat
  final Map<int, Offset> _pointers = {};
  int _maxFingers = 0;
  double _totalTravel = 0;
  DateTime? _gestureStart;
  double _pendingDx = 0;
  double _pendingDy = 0;
  double _pendingScrollDx = 0;
  double _pendingScrollDy = 0;
  Timer? _flushTimer;
  Timer? _heartbeatTimer;
  Timer? _appsTimeoutTimer;

  // Signature pad
  final List<_SignatureStroke> _strokes = [];
  _SignatureStroke? _activeStroke;
  Color _inkColor = const Color(0xFF111827);
  Size _canvasSize = const Size(320, 180);

  StreamSubscription<List<DeskAppItem>>? _appsSub;
  StreamSubscription<Map<String, dynamic>>? _captureSub;

  @override
  void initState() {
    super.initState();
    _availableApps = List.of(widget.initialApps);
    _cacheIcons(_availableApps);
    _recording = widget.initialRecording;
    _appsSub = widget.appsStream?.listen((apps) {
      if (!mounted) return;
      _cacheIcons(apps);
      setState(() {
        _availableApps = apps;
        _loadingApps = false;
        // Hydrate icon refs for pinned apps.
        final byId = {for (final a in apps) a.desktopId: a};
        _pinnedApps = _pinnedApps.map((p) => byId[p.desktopId] ?? p).toList();
      });
    });
    _captureSub = widget.captureResultStream?.listen((res) {
      if (!mounted) return;
      final ok = res['ok'] == true;
      final rec = res['recording'];
      final savedPath = res['saved_path'] as String?;
      final msg = res['message'] as String?;
      setState(() {
        if (rec is bool) _recording = rec;
      });
      if (savedPath != null && savedPath.isNotEmpty) {
        final name = savedPath.split('/').last;
        _showStatus(ok ? '${msg ?? 'Saved'}: $name' : (msg ?? 'Capture failed'));
      } else if (msg != null && msg.isNotEmpty) {
        _showStatus(msg);
      }
    });
    unawaited(_loadPinnedApps());
    _requestApps();
    _sendCapture('record_status');
    _startHeartbeat();
  }

  @override
  void dispose() {
    _heartbeatTimer?.cancel();
    _flushTimer?.cancel();
    _statusTimer?.cancel();
    _appsTimeoutTimer?.cancel();
    _appsSub?.cancel();
    _captureSub?.cancel();
    _kbCtrl.dispose();
    _kbFocus.dispose();
    _sendMessage(
      EcosystemMessage.deskInputHeartbeat(
        deviceId: widget.deviceId,
        active: false,
        releaseAll: true,
      ),
    );
    super.dispose();
  }

  void _startHeartbeat() {
    _heartbeatTimer?.cancel();
    _heartbeatTimer = Timer.periodic(const Duration(milliseconds: 500), (_) {
      if (!mounted || _inputTab != 0) return;
      _sendMessage(
        EcosystemMessage.deskInputHeartbeat(
          deviceId: widget.deviceId,
          active: true,
        ),
      );
    });
  }

  void _cacheIcons(List<DeskAppItem> apps) {
    for (final app in apps) {
      final b64 = app.iconB64;
      if (b64 == null || b64.isEmpty || _decodedIcons.containsKey(app.desktopId)) {
        continue;
      }
      try {
        _decodedIcons[app.desktopId] = base64Decode(b64);
      } catch (_) {}
    }
  }

  Future<void> _loadPinnedApps() async {
    try {
      final prefs = await SharedPreferences.getInstance();
      final raw = prefs.getString(_pinnedPrefsKey);
      if (raw == null || raw.isEmpty) return;
      final list = (jsonDecode(raw) as List)
          .map((e) => DeskAppItem.fromJson(Map<String, dynamic>.from(e as Map)))
          .where((a) => a.desktopId.isNotEmpty)
          .toList();
      if (mounted) {
        final byId = {for (final a in _availableApps) a.desktopId: a};
        setState(() {
          _pinnedApps = list.map((p) => byId[p.desktopId] ?? p).toList();
        });
      }
    } catch (_) {}
  }

  Future<void> _savePinnedApps() async {
    try {
      final prefs = await SharedPreferences.getInstance();
      final raw = jsonEncode(_pinnedApps.map((a) => a.toPinnedJson()).toList());
      await prefs.setString(_pinnedPrefsKey, raw);
    } catch (_) {}
  }

  void _sendMessage(EcosystemMessage msg) {
    final cb = widget.onSendMessage;
    if (cb != null) {
      unawaited(cb(msg, target: 'pc'));
      return;
    }
    widget.pcWs.send(msg);
  }

  void _showStatus(String text) {
    _statusTimer?.cancel();
    if (!mounted) return;
    setState(() => _statusToast = text);
    _statusTimer = Timer(const Duration(seconds: 3), () {
      if (mounted) setState(() => _statusToast = null);
    });
  }

  void _requestApps() {
    setState(() => _loadingApps = true);
    _sendMessage(
      EcosystemMessage.deskAppsRequest(
        deviceId: widget.deviceId,
        requestId: 'desk-${DateTime.now().millisecondsSinceEpoch}',
        includeIcons: true,
        limit: 80,
      ),
    );
    _appsTimeoutTimer?.cancel();
    _appsTimeoutTimer = Timer(const Duration(seconds: 4), () {
      if (mounted && _loadingApps) {
        setState(() => _loadingApps = false);
      }
    });
  }

  void _launchApp(DeskAppItem app) {
    HapticFeedback.mediumImpact();
    _sendMessage(
      EcosystemMessage.deskAppLaunch(
        deviceId: widget.deviceId,
        desktopId: app.desktopId,
      ),
    );
    _showStatus('Launching ${app.name}…');
  }

  void _sendCapture(String action, {String mode = 'fullscreen'}) {
    _sendMessage(
      EcosystemMessage.deskCapture(
        deviceId: widget.deviceId,
        action: action,
        mode: mode,
        copyToClipboard: true,
      ),
    );
  }

  void _sendKey(String key) {
    HapticFeedback.lightImpact();
    _sendMessage(
      EcosystemMessage.keyAction(widget.deviceId, key, target: 'pc'),
    );
  }

  void _submitKeyboardText({bool enterAfter = false}) {
    final txt = _kbCtrl.text;
    if (txt.isEmpty) {
      if (enterAfter) _sendKey('Return');
      return;
    }
    HapticFeedback.selectionClick();
    _sendMessage(
      EcosystemMessage.textInput(widget.deviceId, txt, target: 'pc'),
    );
    if (enterAfter) {
      _sendKey('Return');
    }
    _kbCtrl.clear();
  }

  Future<void> _confirmPower(String action, String label, String warning) async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) {
        final cs = Theme.of(ctx).colorScheme;
        return AlertDialog(
          title: Text('$label PC?'),
          content: Text(warning),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(ctx, false),
              child: const Text('Cancel'),
            ),
            FilledButton(
              style: action == 'shutdown' || action == 'reboot'
                  ? FilledButton.styleFrom(
                      backgroundColor: cs.error,
                      foregroundColor: cs.onError,
                    )
                  : null,
              onPressed: () => Navigator.pop(ctx, true),
              child: Text(label),
            ),
          ],
        );
      },
    );
    if (ok == true) {
      HapticFeedback.heavyImpact();
      _sendMessage(
        EcosystemMessage.deskPower(deviceId: widget.deviceId, action: action),
      );
      _showStatus('Sent $label command');
    }
  }

  void _scheduleFlush() {
    if (_flushTimer != null) return;
    _flushDeltas();
    _flushTimer = Timer(const Duration(milliseconds: 8), () {
      _flushTimer = null;
      _flushDeltas();
    });
  }

  void _flushDeltas() {
    if (_pendingDx.abs() > 0.05 || _pendingDy.abs() > 0.05) {
      _sendMessage(
        EcosystemMessage.mouseMove(widget.deviceId, _pendingDx, _pendingDy),
      );
      _pendingDx = 0;
      _pendingDy = 0;
    }
    if (_pendingScrollDx.abs() > 0.01 || _pendingScrollDy.abs() > 0.01) {
      _sendMessage(
        EcosystemMessage.mouseScroll(
          widget.deviceId,
          _pendingScrollDy,
          dx: _pendingScrollDx,
        ),
      );
      _pendingScrollDx = 0;
      _pendingScrollDy = 0;
    }
  }

  void _sendClick(String button, {String state = 'click'}) {
    HapticFeedback.selectionClick();
    _flushTimer?.cancel();
    _flushTimer = null;
    _flushDeltas();
    _sendMessage(
      EcosystemMessage.mouseClick(
        widget.deviceId,
        button: button,
        state: state,
      ),
    );
  }

  Future<void> _sendSignature({required String mode}) async {
    if (_strokes.isEmpty) {
      _showStatus('Draw a signature first');
      return;
    }
    HapticFeedback.mediumImpact();
    Uint8List? pngBytes;
    final override = widget.signatureEncoderOverride;
    if (override != null) {
      pngBytes = await override(
        _strokes.map((s) => s.points).toList(),
        _inkColor,
        _canvasSize,
      );
    } else {
      pngBytes = await _renderSignaturePng();
    }
    if (pngBytes == null || pngBytes.isEmpty) {
      _showStatus('Failed to encode signature PNG');
      return;
    }
    _sendMessage(
      EcosystemMessage.deskSignature(
        deviceId: widget.deviceId,
        format: 'png',
        dataB64: base64Encode(pngBytes),
        mode: mode,
      ),
    );
    _showStatus(
      mode == 'clipboard' ? 'Signature copied to PC clipboard' : 'Pasting signature into PC…',
    );
  }

  Future<Uint8List?> _renderSignaturePng() async {
    final w = _canvasSize.width.clamp(120, 1200).round();
    final h = _canvasSize.height.clamp(80, 600).round();
    final recorder = ui.PictureRecorder();
    final canvas = Canvas(recorder, Rect.fromLTWH(0, 0, w.toDouble(), h.toDouble()));
    _SignaturePainter(strokes: _strokes).paint(canvas, Size(w.toDouble(), h.toDouble()));
    final picture = recorder.endRecording();
    final img = await picture.toImage(w, h);
    final data = await img.toByteData(format: ui.ImageByteFormat.png);
    img.dispose();
    return data?.buffer.asUint8List();
  }

  void _openManageAppsSheet() {
    final searchCtrl = TextEditingController();
    showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      showDragHandle: true,
      builder: (ctx) {
        return StatefulBuilder(
          builder: (ctx, setSheetState) {
            final cs = Theme.of(ctx).colorScheme;
            final q = searchCtrl.text.trim().toLowerCase();
            final filtered = _availableApps.where((a) {
              if (q.isEmpty) return true;
              return a.name.toLowerCase().contains(q) ||
                  a.desktopId.toLowerCase().contains(q);
            }).toList();
            final pinnedIds = _pinnedApps.map((p) => p.desktopId).toSet();
            return SafeArea(
              child: Padding(
                padding: EdgeInsets.fromLTRB(
                  16,
                  4,
                  16,
                  MediaQuery.of(ctx).viewInsets.bottom + 16,
                ),
                child: SizedBox(
                  height: MediaQuery.of(ctx).size.height * 0.68,
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      Row(
                        children: [
                          Expanded(
                            child: Text(
                              'Manage PC App Dock',
                              style: TextStyle(
                                fontSize: 18,
                                fontWeight: FontWeight.w900,
                                color: cs.onSurface,
                              ),
                            ),
                          ),
                          IconButton(
                            tooltip: 'Refresh PC apps',
                            onPressed: () {
                              _requestApps();
                              setSheetState(() {});
                            },
                            icon: const Icon(Icons.refresh_rounded),
                          ),
                        ],
                      ),
                      const SizedBox(height: 8),
                      TextField(
                        controller: searchCtrl,
                        onChanged: (_) => setSheetState(() {}),
                        decoration: InputDecoration(
                          hintText: 'Search installed KDE apps…',
                          prefixIcon: const Icon(Icons.search_rounded),
                          filled: true,
                          fillColor: cs.elevatedControl,
                          border: OutlineInputBorder(
                            borderRadius: BorderRadius.circular(18),
                            borderSide: BorderSide.none,
                          ),
                        ),
                      ),
                      const SizedBox(height: 10),
                      Expanded(
                        child: filtered.isEmpty
                            ? Center(
                                child: Text(
                                  _loadingApps
                                      ? 'Loading PC applications…'
                                      : 'No apps found. Tap refresh when PC is connected.',
                                  style: TextStyle(color: cs.onSurfaceVariant),
                                ),
                              )
                            : ListView.builder(
                                itemCount: filtered.length,
                                itemBuilder: (_, i) {
                                  final app = filtered[i];
                                  final pinned = pinnedIds.contains(app.desktopId);
                                  return ListTile(
                                    leading: _appIcon(app, cs, size: 32),
                                    title: Text(
                                      app.name,
                                      style: const TextStyle(fontWeight: FontWeight.w700),
                                    ),
                                    subtitle: Text(
                                      app.execHint ?? app.desktopId,
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                    ),
                                    trailing: IconButton(
                                      icon: Icon(
                                        pinned
                                            ? Icons.push_pin_rounded
                                            : Icons.push_pin_outlined,
                                        color: pinned ? cs.primary : cs.onSurfaceVariant,
                                      ),
                                      onPressed: () {
                                        setState(() {
                                          if (pinned) {
                                            _pinnedApps.removeWhere(
                                              (p) => p.desktopId == app.desktopId,
                                            );
                                          } else {
                                            _pinnedApps.add(app);
                                          }
                                        });
                                        setSheetState(() {});
                                        unawaited(_savePinnedApps());
                                      },
                                    ),
                                    onTap: () => _launchApp(app),
                                  );
                                },
                              ),
                      ),
                    ],
                  ),
                ),
              ),
            );
          },
        );
      },
    );
  }

  void _openQuickDrawer() {
    showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      showDragHandle: true,
      builder: (ctx) {
        final cs = Theme.of(ctx).colorScheme;
        final title = (widget.pcMedia?['title'] as String?) ?? '';
        final status = (widget.pcMedia?['status'] as String?) ?? 'stopped';
        final volume = (widget.pcMedia?['volume'] as num?)?.toDouble() ?? 0.5;
        return SafeArea(
          child: Padding(
            padding: const EdgeInsets.fromLTRB(20, 4, 20, 20),
            child: SingleChildScrollView(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                mainAxisSize: MainAxisSize.min,
                children: [
                  Text(
                    'Desk Controls',
                    style: TextStyle(
                      fontSize: 20,
                      fontWeight: FontWeight.w900,
                      color: cs.onSurface,
                    ),
                  ),
                  const SizedBox(height: 12),
                  // Reuse existing PC media/volume controls
                  Container(
                    padding: const EdgeInsets.all(14),
                    decoration: BoxDecoration(
                      color: cs.cardSurface,
                      borderRadius: BorderRadius.circular(20),
                      border: Border.all(color: cs.cardBorder),
                    ),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        Row(
                          children: [
                            Icon(Icons.music_note_rounded, color: cs.primary, size: 18),
                            const SizedBox(width: 8),
                            Expanded(
                              child: Text(
                                title.isNotEmpty ? title : 'PC Media (${status.toUpperCase()})',
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: const TextStyle(fontWeight: FontWeight.w800),
                              ),
                            ),
                            IconButton(
                              onPressed: () => widget.onControlPcMedia?.call('previous'),
                              icon: const Icon(Icons.skip_previous_rounded),
                            ),
                            IconButton.filled(
                              onPressed: () => widget.onControlPcMedia?.call('play_pause'),
                              icon: Icon(
                                status == 'playing'
                                    ? Icons.pause_rounded
                                    : Icons.play_arrow_rounded,
                              ),
                            ),
                            IconButton(
                              onPressed: () => widget.onControlPcMedia?.call('next'),
                              icon: const Icon(Icons.skip_next_rounded),
                            ),
                          ],
                        ),
                        Row(
                          children: [
                            IconButton(
                              tooltip: 'Mute PC',
                              onPressed: () => widget.onControlPcMedia?.call('volume_mute'),
                              icon: const Icon(Icons.volume_mute_rounded),
                            ),
                            Expanded(
                              child: Slider(
                                value: volume.clamp(0.0, 1.0),
                                onChanged: (v) => widget.onControlPcMedia?.call(
                                  'set_volume',
                                  volume: v,
                                ),
                              ),
                            ),
                            Text('${(volume * 100).round()}%'),
                          ],
                        ),
                      ],
                    ),
                  ),
                  const SizedBox(height: 12),
                  // Capture & Fullscreen
                  Wrap(
                    spacing: 8,
                    runSpacing: 8,
                    children: [
                      FilledButton.tonalIcon(
                        key: const Key('desk_btn_screenshot'),
                        onPressed: () {
                          Navigator.pop(ctx);
                          _sendCapture('screenshot');
                        },
                        icon: const Icon(Icons.screenshot_monitor_rounded),
                        label: const Text('Screenshot'),
                      ),
                      FilledButton.tonalIcon(
                        key: const Key('desk_btn_record'),
                        style: _recording
                            ? FilledButton.styleFrom(
                                backgroundColor: cs.errorContainer,
                                foregroundColor: cs.onErrorContainer,
                              )
                            : null,
                        onPressed: () {
                          Navigator.pop(ctx);
                          _sendCapture(_recording ? 'record_stop' : 'record_start');
                        },
                        icon: Icon(
                          _recording
                              ? Icons.stop_circle_rounded
                              : Icons.fiber_manual_record_rounded,
                        ),
                        label: Text(_recording ? 'Stop Recording' : 'Record Screen'),
                      ),
                      FilledButton.tonalIcon(
                        onPressed: () {
                          Navigator.pop(ctx);
                          _sendKey('F11');
                        },
                        icon: const Icon(Icons.fullscreen_rounded),
                        label: const Text('Fullscreen (F11)'),
                      ),
                    ],
                  ),
                  const SizedBox(height: 14),
                  Text(
                    'Power (Confirmation Required)',
                    style: TextStyle(
                      fontSize: 12,
                      fontWeight: FontWeight.w800,
                      color: cs.onSurfaceVariant,
                    ),
                  ),
                  const SizedBox(height: 8),
                  Wrap(
                    spacing: 8,
                    runSpacing: 8,
                    children: [
                      OutlinedButton.icon(
                        key: const Key('desk_power_lock'),
                        onPressed: () {
                          Navigator.pop(ctx);
                          _confirmPower('lock', 'Lock', 'Lock the KDE Plasma session now?');
                        },
                        icon: const Icon(Icons.lock_outline_rounded),
                        label: const Text('Lock'),
                      ),
                      OutlinedButton.icon(
                        key: const Key('desk_power_sleep'),
                        onPressed: () {
                          Navigator.pop(ctx);
                          _confirmPower('sleep', 'Sleep', 'Suspend the PC to RAM?');
                        },
                        icon: const Icon(Icons.bedtime_outlined),
                        label: const Text('Sleep'),
                      ),
                      OutlinedButton.icon(
                        key: const Key('desk_power_reboot'),
                        onPressed: () {
                          Navigator.pop(ctx);
                          _confirmPower('reboot', 'Reboot', 'Restart the PC now?');
                        },
                        icon: const Icon(Icons.restart_alt_rounded),
                        label: const Text('Reboot'),
                      ),
                      OutlinedButton.icon(
                        key: const Key('desk_power_shutdown'),
                        style: OutlinedButton.styleFrom(foregroundColor: cs.error),
                        onPressed: () {
                          Navigator.pop(ctx);
                          _confirmPower('shutdown', 'Shutdown', 'Power off the PC now?');
                        },
                        icon: const Icon(Icons.power_settings_new_rounded),
                        label: const Text('Shutdown'),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ),
        );
      },
    );
  }

  Widget _appIcon(DeskAppItem app, ColorScheme cs, {double size = 36}) {
    final bytes = _decodedIcons[app.desktopId];
    if (bytes != null) {
      return ClipRRect(
        borderRadius: BorderRadius.circular(10),
        child: Image.memory(
          bytes,
          width: size,
          height: size,
          fit: BoxFit.contain,
          gaplessPlayback: true,
        ),
      );
    }
    return Container(
      width: size,
      height: size,
      decoration: BoxDecoration(
        color: cs.primaryContainer,
        borderRadius: BorderRadius.circular(10),
      ),
      alignment: Alignment.center,
      child: Text(
        app.name.isNotEmpty ? app.name[0].toUpperCase() : '?',
        style: TextStyle(
          fontWeight: FontWeight.w900,
          fontSize: size * 0.48,
          color: cs.onPrimaryContainer,
        ),
      ),
    );
  }

  Widget _buildAppDockPanel(ColorScheme cs) {
    final items = _pinnedApps.isNotEmpty ? _pinnedApps : _availableApps.take(12).toList();
    return Container(
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(
        color: cs.cardSurface,
        borderRadius: BorderRadius.circular(24),
        border: Border.all(color: cs.cardBorder),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              Icon(Icons.apps_rounded, size: 18, color: cs.primary),
              const SizedBox(width: 6),
              const Expanded(
                child: Text(
                  'App Dock',
                  style: TextStyle(fontSize: 15, fontWeight: FontWeight.w900),
                ),
              ),
              IconButton(
                tooltip: 'Add / reorder apps',
                visualDensity: VisualDensity.compact,
                onPressed: _openManageAppsSheet,
                icon: const Icon(Icons.add_circle_outline_rounded),
              ),
            ],
          ),
          const SizedBox(height: 8),
          Expanded(
            child: items.isEmpty
                ? Center(
                    child: TextButton.icon(
                      onPressed: _requestApps,
                      icon: const Icon(Icons.refresh_rounded),
                      label: Text(_loadingApps ? 'Loading PC apps…' : 'Load PC Apps'),
                    ),
                  )
                : GridView.builder(
                    gridDelegate: const SliverGridDelegateWithFixedCrossAxisCount(
                      crossAxisCount: 3,
                      mainAxisSpacing: 8,
                      crossAxisSpacing: 8,
                      childAspectRatio: 1.0,
                    ),
                    itemCount: items.length,
                    itemBuilder: (_, index) {
                      final app = items[index];
                      final tile = Material(
                        color: cs.elevatedControl,
                        borderRadius: BorderRadius.circular(16),
                        child: InkWell(
                          key: Key('desk_app_${app.desktopId}'),
                          borderRadius: BorderRadius.circular(16),
                          onTap: () => _launchApp(app),
                          child: Padding(
                            padding: const EdgeInsets.all(6),
                            child: Column(
                              mainAxisAlignment: MainAxisAlignment.center,
                              children: [
                                _appIcon(app, cs, size: 34),
                                const SizedBox(height: 5),
                                Text(
                                  app.name,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  textAlign: TextAlign.center,
                                  style: const TextStyle(
                                    fontSize: 11,
                                    fontWeight: FontWeight.w700,
                                  ),
                                ),
                              ],
                            ),
                          ),
                        ),
                      );
                      if (_pinnedApps.isEmpty) return tile;
                      return DragTarget<int>(
                        onAcceptWithDetails: (details) {
                          final from = details.data;
                          if (from == index || from < 0 || from >= _pinnedApps.length) return;
                          HapticFeedback.selectionClick();
                          setState(() {
                            final moved = _pinnedApps.removeAt(from);
                            _pinnedApps.insert(index, moved);
                          });
                          unawaited(_savePinnedApps());
                        },
                        builder: (ctx, candidates, _) {
                          return LongPressDraggable<int>(
                            data: index,
                            feedback: Material(
                              color: Colors.transparent,
                              child: Opacity(opacity: 0.85, child: SizedBox(width: 84, height: 84, child: tile)),
                            ),
                            child: Container(
                              decoration: candidates.isNotEmpty
                                  ? BoxDecoration(
                                      borderRadius: BorderRadius.circular(16),
                                      border: Border.all(color: cs.primary, width: 2),
                                    )
                                  : null,
                              child: tile,
                            ),
                          );
                        },
                      );
                    },
                  ),
          ),
        ],
      ),
    );
  }

  Widget _buildInputPanel(ColorScheme cs) {
    return Container(
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(
        color: cs.cardSurface,
        borderRadius: BorderRadius.circular(24),
        border: Border.all(color: cs.cardBorder),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          SegmentedButton<int>(
            segments: const [
              ButtonSegment(
                value: 0,
                icon: Icon(Icons.touch_app_rounded, size: 16),
                label: Text('Pad'),
              ),
              ButtonSegment(
                value: 1,
                icon: Icon(Icons.keyboard_alt_outlined, size: 16),
                label: Text('Keys'),
              ),
              ButtonSegment(
                value: 2,
                icon: Icon(Icons.draw_rounded, size: 16),
                label: Text('Sign'),
              ),
            ],
            selected: {_inputTab},
            onSelectionChanged: (s) {
              HapticFeedback.selectionClick();
              final next = s.first;
              if (_inputTab == 0 && next != 0) {
                _sendMessage(
                  EcosystemMessage.deskInputHeartbeat(
                    deviceId: widget.deviceId,
                    active: false,
                    releaseAll: true,
                  ),
                );
              }
              setState(() => _inputTab = next);
            },
          ),
          const SizedBox(height: 10),
          Expanded(
            child: switch (_inputTab) {
              1 => _buildKeyboardTab(cs),
              2 => _buildSignatureTab(cs),
              _ => _buildTouchpadTab(cs),
            },
          ),
        ],
      ),
    );
  }

  Widget _buildTouchpadTab(ColorScheme cs) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Expanded(
          child: Listener(
            behavior: HitTestBehavior.opaque,
            onPointerDown: (e) {
              if (_pointers.isEmpty) {
                _gestureStart = DateTime.now();
                _totalTravel = 0;
                _maxFingers = 0;
              }
              _pointers[e.pointer] = e.localPosition;
              if (_pointers.length > _maxFingers) _maxFingers = _pointers.length;
            },
            onPointerMove: (e) {
              final prev = _pointers[e.pointer];
              _pointers[e.pointer] = e.localPosition;
              if (prev == null) return;
              final d = e.localPosition - prev;
              _totalTravel += d.distance;
              if (_pointers.length == 1) {
                _pendingDx += d.dx * _sensitivity;
                _pendingDy += d.dy * _sensitivity;
                _scheduleFlush();
              } else if (_pointers.length >= 2) {
                _pendingScrollDx += -d.dx * 0.25;
                _pendingScrollDy += -d.dy * 0.25;
                _scheduleFlush();
              }
            },
            onPointerUp: (e) {
              _pointers.remove(e.pointer);
              if (_pointers.isEmpty) {
                final elapsed = _gestureStart != null
                    ? DateTime.now().difference(_gestureStart!)
                    : const Duration(seconds: 1);
                if (_totalTravel < 12 && elapsed < const Duration(milliseconds: 280)) {
                  _sendClick(_maxFingers >= 2 ? 'right' : 'left');
                }
              }
            },
            onPointerCancel: (e) => _pointers.remove(e.pointer),
            child: Container(
              key: const Key('desk_touchpad_surface'),
              decoration: BoxDecoration(
                color: cs.elevatedControl,
                borderRadius: BorderRadius.circular(20),
                border: Border.all(color: cs.cardBorder),
              ),
              alignment: Alignment.center,
              child: Text(
                '1 finger move · Tap click · 2 fingers scroll',
                style: TextStyle(fontSize: 12, color: cs.onSurfaceVariant),
              ),
            ),
          ),
        ),
        const SizedBox(height: 8),
        Row(
          children: [
            Expanded(
              child: FilledButton.tonal(
                onPressed: () {
                  if (_dragLocked) {
                    _sendClick('left', state: 'up');
                    setState(() => _dragLocked = false);
                  } else {
                    _sendClick('left');
                  }
                },
                child: Text(_dragLocked ? 'Drop' : 'Left'),
              ),
            ),
            const SizedBox(width: 6),
            IconButton.filledTonal(
              tooltip: 'Toggle drag lock',
              isSelected: _dragLocked,
              onPressed: () {
                if (_dragLocked) {
                  _sendClick('left', state: 'up');
                  setState(() => _dragLocked = false);
                } else {
                  _sendClick('left', state: 'down');
                  setState(() => _dragLocked = true);
                }
              },
              icon: Icon(_dragLocked ? Icons.pan_tool_rounded : Icons.pan_tool_outlined),
            ),
            const SizedBox(width: 6),
            Expanded(
              child: FilledButton.tonal(
                onPressed: () => _sendClick('right'),
                child: const Text('Right'),
              ),
            ),
          ],
        ),
        Row(
          children: [
            Text('Sens', style: TextStyle(fontSize: 11, color: cs.onSurfaceVariant)),
            Expanded(
              child: Slider(
                value: _sensitivity,
                min: 0.5,
                max: 3.5,
                onChanged: (v) => setState(() => _sensitivity = v),
              ),
            ),
            Text('${_sensitivity.toStringAsFixed(1)}×',
                style: const TextStyle(fontSize: 11, fontWeight: FontWeight.w700)),
          ],
        ),
      ],
    );
  }

  Widget _buildKeyboardTab(ColorScheme cs) {
    const shortcuts = [
      ('Esc', 'Escape'),
      ('Tab', 'Tab'),
      ('Enter', 'Return'),
      ('Bksp', 'Backspace'),
      ('←', 'LeftArrow'),
      ('↑', 'UpArrow'),
      ('↓', 'DownArrow'),
      ('→', 'RightArrow'),
      ('Ctrl+C', 'Ctrl+C'),
      ('Ctrl+V', 'Ctrl+V'),
      ('Ctrl+Z', 'Ctrl+Z'),
      ('F11', 'F11'),
    ];
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Row(
          children: [
            Expanded(
              child: TextField(
                key: const Key('desk_keyboard_field'),
                controller: _kbCtrl,
                focusNode: _kbFocus,
                textInputAction: TextInputAction.send,
                onSubmitted: (_) => _submitKeyboardText(enterAfter: true),
                decoration: InputDecoration(
                  hintText: 'Type UTF-8 / French AZERTY text…',
                  filled: true,
                  fillColor: cs.elevatedControl,
                  border: OutlineInputBorder(
                    borderRadius: BorderRadius.circular(16),
                    borderSide: BorderSide.none,
                  ),
                ),
              ),
            ),
            const SizedBox(width: 8),
            FilledButton(
              key: const Key('desk_keyboard_send'),
              onPressed: () => _submitKeyboardText(enterAfter: false),
              child: const Text('Send'),
            ),
          ],
        ),
        const SizedBox(height: 10),
        Expanded(
          child: SingleChildScrollView(
            child: Wrap(
              spacing: 6,
              runSpacing: 6,
              children: [
                for (final (label, wireKey) in shortcuts)
                  ActionChip(
                    label: Text(label, style: const TextStyle(fontWeight: FontWeight.w700)),
                    onPressed: () => _sendKey(wireKey),
                  ),
              ],
            ),
          ),
        ),
      ],
    );
  }

  Widget _buildSignatureTab(ColorScheme cs) {
    final inks = <Color>[
      const Color(0xFF111827),
      const Color(0xFF1D4ED8),
      const Color(0xFFDC2626),
      cs.primary,
    ];
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Expanded(
          child: LayoutBuilder(
            builder: (context, constraints) {
              _canvasSize = Size(constraints.maxWidth, constraints.maxHeight);
              return Container(
                key: const Key('desk_signature_canvas'),
                decoration: BoxDecoration(
                  color: Colors.white,
                  borderRadius: BorderRadius.circular(18),
                  border: Border.all(color: cs.cardBorder),
                ),
                clipBehavior: Clip.antiAlias,
                child: GestureDetector(
                  onPanStart: (d) {
                    final s = _SignatureStroke(points: [d.localPosition], color: _inkColor);
                    setState(() {
                      _activeStroke = s;
                      _strokes.add(s);
                    });
                  },
                  onPanUpdate: (d) {
                    final s = _activeStroke;
                    if (s == null) return;
                    setState(() => s.points.add(d.localPosition));
                  },
                  onPanEnd: (_) => _activeStroke = null,
                  child: CustomPaint(
                    painter: _SignaturePainter(strokes: _strokes),
                    size: Size.infinite,
                  ),
                ),
              );
            },
          ),
        ),
        const SizedBox(height: 8),
        Row(
          children: [
            for (final c in inks)
              Padding(
                padding: const EdgeInsets.only(right: 6),
                child: GestureDetector(
                  onTap: () => setState(() => _inkColor = c),
                  child: Container(
                    width: 24,
                    height: 24,
                    decoration: BoxDecoration(
                      color: c,
                      shape: BoxShape.circle,
                      border: Border.all(
                        color: _inkColor == c ? cs.primary : Colors.black26,
                        width: _inkColor == c ? 3 : 1,
                      ),
                    ),
                  ),
                ),
              ),
            const Spacer(),
            IconButton(
              tooltip: 'Undo stroke',
              onPressed: _strokes.isEmpty
                  ? null
                  : () => setState(() => _strokes.removeLast()),
              icon: const Icon(Icons.undo_rounded),
            ),
            IconButton(
              tooltip: 'Clear signature',
              onPressed: _strokes.isEmpty ? null : () => setState(() => _strokes.clear()),
              icon: const Icon(Icons.delete_outline_rounded),
            ),
          ],
        ),
        const SizedBox(height: 6),
        Row(
          children: [
            Expanded(
              child: OutlinedButton.icon(
                key: const Key('desk_signature_copy'),
                onPressed: () => _sendSignature(mode: 'clipboard'),
                icon: const Icon(Icons.copy_rounded, size: 16),
                label: const Text('Copy PNG'),
              ),
            ),
            const SizedBox(width: 8),
            Expanded(
              child: FilledButton.icon(
                key: const Key('desk_signature_paste'),
                onPressed: () => _sendSignature(mode: 'paste'),
                icon: const Icon(Icons.send_rounded, size: 16),
                label: const Text('Paste'),
              ),
            ),
          ],
        ),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final isLandscape = MediaQuery.of(context).size.width >
        MediaQuery.of(context).size.height;

    return Scaffold(
      appBar: AppBar(
        title: Row(
          children: [
            const Text('Desk Companion', style: TextStyle(fontWeight: FontWeight.w900)),
            const SizedBox(width: 8),
            if (_recording)
              Container(
                padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 3),
                decoration: BoxDecoration(
                  color: cs.errorContainer,
                  borderRadius: BorderRadius.circular(12),
                ),
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Icon(Icons.fiber_manual_record_rounded, size: 12, color: cs.error),
                    const SizedBox(width: 4),
                    Text(
                      'REC',
                      style: TextStyle(
                        fontSize: 11,
                        fontWeight: FontWeight.w900,
                        color: cs.onErrorContainer,
                      ),
                    ),
                  ],
                ),
              ),
          ],
        ),
        actions: [
          IconButton(
            tooltip: 'Screenshot',
            onPressed: () => _sendCapture('screenshot'),
            icon: const Icon(Icons.screenshot_monitor_rounded),
          ),
          IconButton(
            key: const Key('desk_open_controls'),
            tooltip: 'Desk controls',
            onPressed: _openQuickDrawer,
            icon: const Icon(Icons.tune_rounded),
          ),
        ],
      ),
      body: SafeArea(
        child: Padding(
          padding: const EdgeInsets.fromLTRB(12, 4, 12, 12),
          child: Column(
            children: [
              if (!widget.pcConnected)
                Container(
                  width: double.infinity,
                  margin: const EdgeInsets.only(bottom: 8),
                  padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
                  decoration: BoxDecoration(
                    color: cs.errorContainer,
                    borderRadius: BorderRadius.circular(14),
                  ),
                  child: Text(
                    'PC Hub not connected — connect to launch apps or inject input.',
                    style: TextStyle(
                      fontSize: 12,
                      fontWeight: FontWeight.w700,
                      color: cs.onErrorContainer,
                    ),
                  ),
                ),
              if (_statusToast != null)
                Container(
                  width: double.infinity,
                  margin: const EdgeInsets.only(bottom: 8),
                  padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
                  decoration: BoxDecoration(
                    color: cs.primaryContainer,
                    borderRadius: BorderRadius.circular(12),
                  ),
                  child: Text(
                    _statusToast!,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(
                      fontSize: 12,
                      fontWeight: FontWeight.w700,
                      color: cs.onPrimaryContainer,
                    ),
                  ),
                ),
              Expanded(
                child: isLandscape
                    ? Row(
                        children: [
                          Expanded(flex: 5, child: _buildAppDockPanel(cs)),
                          const SizedBox(width: 10),
                          Expanded(flex: 6, child: _buildInputPanel(cs)),
                        ],
                      )
                    : Column(
                        children: [
                          Expanded(flex: 4, child: _buildAppDockPanel(cs)),
                          const SizedBox(height: 10),
                          Expanded(flex: 5, child: _buildInputPanel(cs)),
                        ],
                      ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
