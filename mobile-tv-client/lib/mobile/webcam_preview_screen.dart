import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../core/clipboard_bridge.dart';

/// Material 3 Expressive live preview screen for PC Webcam (`Pixel Webcam`)
/// and independent wireless microphone (`Pixel_Mic` over PipeWire).
class WebcamPreviewScreen extends StatefulWidget {
  final PlatformBridge platformBridge;
  final bool initialStreaming;
  final bool initialMicStreaming;
  final String initialFacing;
  final String initialResolution;
  final void Function({
    required bool streaming,
    required String facing,
    required String resolution,
  })? onStateChanged;
  final ValueChanged<bool>? onMicStateChanged;

  const WebcamPreviewScreen({
    super.key,
    required this.platformBridge,
    this.initialStreaming = false,
    this.initialMicStreaming = false,
    this.initialFacing = 'back',
    this.initialResolution = '720p',
    this.onStateChanged,
    this.onMicStateChanged,
  });

  @override
  State<WebcamPreviewScreen> createState() => _WebcamPreviewScreenState();
}

class _WebcamPreviewScreenState extends State<WebcamPreviewScreen> {
  static const String _previewViewType = 'com.ecosystem.client/webcam_preview';

  Timer? _pollTimer;
  late bool _streaming;
  late bool _micStreaming;
  late String _facing;
  late String _resolution;
  bool _busy = false;
  bool _micBusy = false;
  int _framesSent = 0;
  int _micLevelPct = 0;
  String _status = 'idle';
  String _micStatus = 'idle';
  String? _lastError;
  String? _micError;

  @override
  void initState() {
    super.initState();
    _streaming = widget.initialStreaming;
    _micStreaming = widget.initialMicStreaming;
    _facing = widget.initialFacing;
    _resolution = widget.initialResolution;
    unawaited(_refreshStatus());
    _pollTimer = Timer.periodic(
      const Duration(milliseconds: 500),
      (_) => unawaited(_refreshStatus()),
    );
  }

  @override
  void dispose() {
    _pollTimer?.cancel();
    super.dispose();
  }

  void _notifyParent() {
    widget.onStateChanged?.call(
      streaming: _streaming,
      facing: _facing,
      resolution: _resolution,
    );
  }

  Future<void> _refreshStatus() async {
    final results = await Future.wait<Map<String, dynamic>?>([
      widget.platformBridge.getContinuityCameraStatus(),
      widget.platformBridge.getContinuityMicStatus(),
    ]);
    if (!mounted) return;
    final cam = results[0];
    final mic = results[1];
    setState(() {
      if (cam != null) {
        _streaming = cam['active'] == true;
        _facing = (cam['facing'] as String?) ?? _facing;
        _framesSent = (cam['framesSent'] as num?)?.toInt() ?? 0;
        _status = (cam['status'] as String?) ??
            (_streaming ? 'streaming' : 'idle');
        final err = cam['lastError'] as String?;
        _lastError = (err != null && err.isNotEmpty) ? err : null;
      }
      if (mic != null) {
        _micStreaming = mic['active'] == true;
        _micLevelPct = (mic['levelPct'] as num?)?.toInt() ?? 0;
        _micStatus = (mic['status'] as String?) ??
            (_micStreaming ? 'streaming' : 'idle');
        final merr = mic['lastError'] as String?;
        _micError = (merr != null && merr.isNotEmpty) ? merr : null;
      }
    });
    _notifyParent();
    widget.onMicStateChanged?.call(_micStreaming);
  }

  Future<void> _toggleStream() async {
    if (_busy) return;
    HapticFeedback.lightImpact();
    setState(() {
      _busy = true;
      _lastError = null;
    });
    try {
      if (_streaming) {
        await widget.platformBridge.stopContinuityCamera();
        if (mounted) {
          setState(() {
            _streaming = false;
            _status = 'stopped';
          });
          _notifyParent();
        }
      } else {
        final is1080 = _resolution == '1080p';
        final ok = await widget.platformBridge.startContinuityCamera(
          facing: _facing,
          width: is1080 ? 1920 : 1280,
          height: is1080 ? 1080 : 720,
          fps: 30,
        );
        if (mounted) {
          setState(() {
            _streaming = ok;
            _status = ok ? 'connecting' : 'error';
            _lastError = ok
                ? null
                : 'Grant Camera permission and verify PC Hub is connected.';
          });
          _notifyParent();
        }
      }
    } finally {
      if (mounted) setState(() => _busy = false);
      unawaited(_refreshStatus());
    }
  }

  Future<void> _toggleMic() async {
    if (_micBusy) return;
    HapticFeedback.lightImpact();
    setState(() {
      _micBusy = true;
      _micError = null;
    });
    try {
      if (_micStreaming) {
        await widget.platformBridge.stopContinuityMic();
        if (mounted) {
          setState(() {
            _micStreaming = false;
            _micLevelPct = 0;
            _micStatus = 'stopped';
          });
          widget.onMicStateChanged?.call(false);
        }
      } else {
        final ok = await widget.platformBridge.startContinuityMic();
        if (mounted) {
          setState(() {
            _micStreaming = ok;
            _micStatus = ok ? 'connecting' : 'error';
            _micError = ok
                ? null
                : 'Grant Microphone permission and verify PC Hub is connected.';
          });
          widget.onMicStateChanged?.call(ok);
        }
      }
    } finally {
      if (mounted) setState(() => _micBusy = false);
      unawaited(_refreshStatus());
    }
  }

  void _flipLens() {
    HapticFeedback.selectionClick();
    setState(() => _facing = _facing == 'front' ? 'back' : 'front');
    if (_streaming) {
      unawaited(widget.platformBridge.switchCameraLens());
    }
    _notifyParent();
  }

  void _setResolution(String res) {
    if (_resolution == res) return;
    HapticFeedback.selectionClick();
    setState(() => _resolution = res);
    _notifyParent();
  }

  String _statusLabel() {
    if (_status == 'error' || _lastError != null) return 'Error';
    if (_streaming && _framesSent > 0) return 'Live · $_framesSent frames';
    if (_streaming) return 'Connecting to PC…';
    return 'Preview ready';
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final statusColor = (_status == 'error' || _lastError != null)
        ? cs.error
        : _streaming
            ? const Color(0xFF22C55E)
            : cs.outline;

    return Scaffold(
      backgroundColor: cs.surface,
      appBar: AppBar(
        backgroundColor: cs.surface,
        elevation: 0,
        title: const Text(
          'PC Webcam',
          style: TextStyle(fontWeight: FontWeight.w800),
        ),
        actions: [
          Padding(
            padding: const EdgeInsets.only(right: 16),
            child: Container(
              padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
              decoration: BoxDecoration(
                color: cs.surfaceContainerHighest,
                borderRadius: BorderRadius.circular(999),
              ),
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Container(
                    width: 8,
                    height: 8,
                    decoration: BoxDecoration(
                      color: statusColor,
                      shape: BoxShape.circle,
                    ),
                  ),
                  const SizedBox(width: 6),
                  Text(
                    _statusLabel(),
                    style: TextStyle(
                      fontSize: 12,
                      fontWeight: FontWeight.w700,
                      color: cs.onSurface,
                    ),
                  ),
                ],
              ),
            ),
          ),
        ],
      ),
      body: SafeArea(
        child: Padding(
          padding: const EdgeInsets.fromLTRB(16, 8, 16, 20),
          child: Column(
            children: [
              Expanded(
                child: ClipRRect(
                  borderRadius: BorderRadius.circular(24),
                  child: Container(
                    width: double.infinity,
                    color: const Color(0xFF0D1014),
                    child: Stack(
                      fit: StackFit.expand,
                      children: [
                        if (Platform.isAndroid && _streaming)
                          const AndroidView(viewType: _previewViewType)
                        else
                          Center(
                            child: Column(
                              mainAxisSize: MainAxisSize.min,
                              children: [
                                Icon(
                                  Icons.videocam_outlined,
                                  size: 56,
                                  color: Colors.white.withValues(alpha: 0.45),
                                ),
                                const SizedBox(height: 12),
                                Text(
                                  'Tap Start Webcam to stream to CachyOS',
                                  style: TextStyle(
                                    color: Colors.white.withValues(alpha: 0.8),
                                    fontWeight: FontWeight.w600,
                                  ),
                                ),
                                const SizedBox(height: 4),
                                Text(
                                  '${_facing == 'front' ? 'Front' : 'Back'} lens · ${_resolution}30',
                                  style: TextStyle(
                                    fontSize: 12,
                                    color: Colors.white.withValues(alpha: 0.55),
                                  ),
                                ),
                              ],
                            ),
                          ),
                        if (_streaming)
                          Positioned(
                            top: 14,
                            left: 14,
                            child: Container(
                              padding: const EdgeInsets.symmetric(
                                horizontal: 10,
                                vertical: 6,
                              ),
                              decoration: BoxDecoration(
                                color: Colors.black.withValues(alpha: 0.62),
                                borderRadius: BorderRadius.circular(999),
                              ),
                              child: Text(
                                '${_facing == 'front' ? 'Front' : 'Back'} · ${_resolution}30',
                                style: const TextStyle(
                                  color: Colors.white,
                                  fontSize: 12,
                                  fontWeight: FontWeight.w700,
                                ),
                              ),
                            ),
                          ),
                      ],
                    ),
                  ),
                ),
              ),
              if (_lastError != null || _micError != null) ...[
                const SizedBox(height: 12),
                Container(
                  width: double.infinity,
                  padding: const EdgeInsets.symmetric(
                    horizontal: 14,
                    vertical: 10,
                  ),
                  decoration: BoxDecoration(
                    color: cs.errorContainer,
                    borderRadius: BorderRadius.circular(14),
                  ),
                  child: Text(
                    _lastError ?? _micError!,
                    style: TextStyle(
                      fontSize: 12,
                      fontWeight: FontWeight.w600,
                      color: cs.onErrorContainer,
                    ),
                  ),
                ),
              ],
              const SizedBox(height: 12),
              Container(
                padding:
                    const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
                decoration: BoxDecoration(
                  color: cs.surfaceContainerHigh,
                  borderRadius: BorderRadius.circular(18),
                ),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Row(
                      children: [
                        Icon(
                          _micStreaming
                              ? Icons.mic_rounded
                              : Icons.mic_none_rounded,
                          size: 20,
                          color: _micStreaming
                              ? const Color(0xFF22C55E)
                              : cs.onSurfaceVariant,
                        ),
                        const SizedBox(width: 10),
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Text(
                                'Share Mic (Pixel_Mic)',
                                style: TextStyle(
                                  fontWeight: FontWeight.w700,
                                  fontSize: 13,
                                  color: cs.onSurface,
                                ),
                              ),
                              Text(
                                _micStreaming
                                    ? (_micStatus == 'streaming'
                                        ? '48 kHz mono · PipeWire active'
                                        : 'Connecting mic…')
                                    : 'Off — independent of camera',
                                style: TextStyle(
                                  fontSize: 11,
                                  color: cs.onSurfaceVariant,
                                ),
                              ),
                            ],
                          ),
                        ),
                        Switch.adaptive(
                          value: _micStreaming,
                          onChanged: _micBusy ? null : (_) => _toggleMic(),
                        ),
                      ],
                    ),
                    if (_micStreaming) ...[
                      const SizedBox(height: 6),
                      ClipRRect(
                        borderRadius: BorderRadius.circular(999),
                        child: LinearProgressIndicator(
                          value: (_micLevelPct / 100.0).clamp(0.0, 1.0),
                          minHeight: 5,
                          backgroundColor: cs.surfaceContainerHighest,
                        ),
                      ),
                    ],
                  ],
                ),
              ),
              const SizedBox(height: 12),
              Row(
                children: [
                  Expanded(
                    child: SegmentedButton<String>(
                      segments: const [
                        ButtonSegment(value: '720p', label: Text('720p30')),
                        ButtonSegment(value: '1080p', label: Text('1080p30')),
                      ],
                      selected: {_resolution},
                      onSelectionChanged: _streaming
                          ? null
                          : (sel) => _setResolution(sel.first),
                    ),
                  ),
                  const SizedBox(width: 12),
                  FilledButton.tonalIcon(
                    onPressed: _busy ? null : _flipLens,
                    icon: const Icon(Icons.cameraswitch_rounded, size: 18),
                    label: Text(_facing == 'front' ? 'Front' : 'Back'),
                  ),
                ],
              ),
              const SizedBox(height: 12),
              SizedBox(
                width: double.infinity,
                height: 52,
                child: FilledButton.icon(
                  onPressed: _busy ? null : _toggleStream,
                  style: FilledButton.styleFrom(
                    backgroundColor: _streaming ? cs.error : cs.primary,
                    foregroundColor: _streaming ? cs.onError : cs.onPrimary,
                    shape: const StadiumBorder(),
                  ),
                  icon: Icon(
                    _streaming
                        ? Icons.stop_rounded
                        : Icons.videocam_rounded,
                  ),
                  label: Text(
                    _streaming ? 'Stop Webcam' : 'Start Webcam',
                    style: const TextStyle(
                      fontWeight: FontWeight.w800,
                      fontSize: 15,
                    ),
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
