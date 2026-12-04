import 'dart:async';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import '../core/protocol.dart';
import '../core/ws_client.dart';

/// Pixel Material 3 Expressive Trackpad following Tesler's Law:
/// - Full-bleed expressive squircle surface occupies the main viewport
/// - Leading-edge + 8ms (~120Hz) delta coalescing for ultra-snappy Wayland cursor & 2-finger scroll
/// - Tuning & keyboard live in a clean collapsible pill bar so the pad stays uncluttered
class TouchpadScreen extends StatefulWidget {
  final String deviceId;
  final EcosystemWsClient wsClient;

  const TouchpadScreen({
    super.key,
    required this.deviceId,
    required this.wsClient,
  });

  @override
  State<TouchpadScreen> createState() => _TouchpadScreenState();
}

class _TouchpadScreenState extends State<TouchpadScreen> {
  final TextEditingController _textController = TextEditingController();
  double _sensitivity = 1.8;
  bool _naturalScroll = true;
  bool _showControls = false;
  bool _isTouching = false;

  final Map<int, Offset> _pointers = {};
  int _maxFingersInGesture = 0;
  DateTime? _gestureStart;
  double _totalTravel = 0;
  int? _scrollPrimaryPointer;

  double _pendingMoveDx = 0;
  double _pendingMoveDy = 0;
  double _pendingScrollDx = 0;
  double _pendingScrollDy = 0;
  Timer? _flushTimer;

  void _scheduleFlush() {
    if (_flushTimer != null) return;
    _flushDeltas(); // Leading-edge immediate send (0ms initial lag)
    _flushTimer = Timer(const Duration(milliseconds: 8), () {
      _flushTimer = null;
      _flushDeltas();
    });
  }

  void _flushDeltas() {
    if (_pendingMoveDx.abs() > 0.05 || _pendingMoveDy.abs() > 0.05) {
      widget.wsClient.send(
        EcosystemMessage.mouseMove(
          widget.deviceId,
          _pendingMoveDx,
          _pendingMoveDy,
        ),
      );
      _pendingMoveDx = 0;
      _pendingMoveDy = 0;
    }
    if (_pendingScrollDx.abs() > 0.01 || _pendingScrollDy.abs() > 0.01) {
      widget.wsClient.send(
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

  void _queueMove(double dx, double dy) {
    _pendingMoveDx += dx * _sensitivity;
    _pendingMoveDy += dy * _sensitivity;
    _scheduleFlush();
  }

  void _queueScroll(double dx, double dy) {
    final dir = _naturalScroll ? -1.0 : 1.0;
    _pendingScrollDx += dx * dir * 0.25;
    _pendingScrollDy += dy * dir * 0.25;
    _scheduleFlush();
  }

  void _sendClick(String button, {String state = 'click'}) {
    HapticFeedback.selectionClick();
    _flushTimer?.cancel();
    _flushTimer = null;
    _flushDeltas();
    widget.wsClient.send(
      EcosystemMessage.mouseClick(widget.deviceId, button: button, state: state),
    );
  }

  void _sendKey(String key) {
    HapticFeedback.lightImpact();
    widget.wsClient.send(EcosystemMessage.keyAction(widget.deviceId, key));
  }

  void _submitText() {
    final text = _textController.text;
    if (text.isEmpty) return;
    widget.wsClient.send(EcosystemMessage.textInput(widget.deviceId, text));
    _textController.clear();
  }

  void _onPointerDown(PointerDownEvent event) {
    if (_pointers.isEmpty) {
      _gestureStart = DateTime.now();
      _totalTravel = 0;
      _maxFingersInGesture = 0;
      _scrollPrimaryPointer = event.pointer;
      setState(() => _isTouching = true);
    }
    _pointers[event.pointer] = event.localPosition;
    if (_pointers.length > _maxFingersInGesture) {
      _maxFingersInGesture = _pointers.length;
    }
  }

  void _onPointerMove(PointerMoveEvent event) {
    final prev = _pointers[event.pointer];
    _pointers[event.pointer] = event.localPosition;
    if (prev == null) return;

    final delta = event.localPosition - prev;
    _totalTravel += delta.distance;

    if (_pointers.length >= 2) {
      _scrollPrimaryPointer ??= event.pointer;
      if (!_pointers.containsKey(_scrollPrimaryPointer)) {
        _scrollPrimaryPointer = event.pointer;
      }
      if (event.pointer == _scrollPrimaryPointer) {
        _queueScroll(delta.dx, delta.dy);
      }
    } else if (_pointers.length == 1 && _maxFingersInGesture == 1) {
      _queueMove(delta.dx, delta.dy);
    }
  }

  void _onPointerUpOrCancel(int pointer, {required bool cancelled}) {
    _pointers.remove(pointer);
    if (_scrollPrimaryPointer == pointer) {
      _scrollPrimaryPointer = _pointers.isNotEmpty ? _pointers.keys.first : null;
    }

    if (_pointers.isEmpty) {
      setState(() => _isTouching = false);
      _flushTimer?.cancel();
      _flushTimer = null;
      _flushDeltas();
      final start = _gestureStart;
      final elapsedMs =
          start != null ? DateTime.now().difference(start).inMilliseconds : 999;

      if (!cancelled && _totalTravel < 12.0 && elapsedMs < 240) {
        if (_maxFingersInGesture >= 2) {
          _sendClick('right');
        } else if (_maxFingersInGesture == 1) {
          _sendClick('left');
        }
      }
      _gestureStart = null;
      _totalTravel = 0;
      _maxFingersInGesture = 0;
      _scrollPrimaryPointer = null;
    }
  }

  @override
  void dispose() {
    _flushTimer?.cancel();
    _textController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;

    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 6, 16, 14),
      child: Column(
        children: [
          // Main Expressive M3 Trackpad Surface
          Expanded(
            child: Listener(
              behavior: HitTestBehavior.opaque,
              onPointerDown: _onPointerDown,
              onPointerMove: _onPointerMove,
              onPointerUp: (e) =>
                  _onPointerUpOrCancel(e.pointer, cancelled: false),
              onPointerCancel: (e) =>
                  _onPointerUpOrCancel(e.pointer, cancelled: true),
              child: AnimatedContainer(
                duration: const Duration(milliseconds: 180),
                width: double.infinity,
                decoration: BoxDecoration(
                  color: _isTouching
                      ? cs.surfaceContainerHigh
                      : cs.surfaceContainer,
                  borderRadius: BorderRadius.circular(32),
                ),
                child: Stack(
                  children: [
                    Positioned.fill(
                      child: CustomPaint(
                        painter: _DotGridPainter(
                          color: cs.onSurface.withValues(alpha: 0.05),
                        ),
                      ),
                    ),
                    Center(
                      child: AnimatedOpacity(
                        duration: const Duration(milliseconds: 180),
                        opacity: _isTouching ? 0.25 : 0.75,
                        child: Column(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            Icon(Icons.swipe_rounded, size: 38, color: cs.primary),
                            const SizedBox(height: 10),
                            Text(
                              'Glide to move • 2 fingers to scroll',
                              style: TextStyle(
                                color: cs.onSurfaceVariant,
                                fontSize: 13,
                                fontWeight: FontWeight.w500,
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                    Positioned(
                      top: 12,
                      right: 12,
                      child: IconButton.filledTonal(
                        tooltip: 'Trackpad speed & options',
                        onPressed: () =>
                            setState(() => _showControls = !_showControls),
                        icon: Icon(
                          _showControls ? Icons.close : Icons.tune_rounded,
                          size: 20,
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),

          if (_showControls) ...[
            const SizedBox(height: 10),
            Container(
              padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
              decoration: BoxDecoration(
                color: cs.surfaceContainer,
                borderRadius: BorderRadius.circular(24),
              ),
              child: Row(
                children: [
                  Text('Speed', style: TextStyle(color: cs.onSurfaceVariant)),
                  Expanded(
                    child: Slider(
                      value: _sensitivity,
                      min: 0.6,
                      max: 4.0,
                      onChanged: (v) => setState(() => _sensitivity = v),
                    ),
                  ),
                  FilterChip(
                    label: const Text('Natural'),
                    selected: _naturalScroll,
                    onSelected: (v) => setState(() => _naturalScroll = v),
                  ),
                ],
              ),
            ),
          ],

          const SizedBox(height: 12),

          // Expressive Segmented Click Pills
          Row(
            children: [
              Expanded(
                flex: 3,
                child: FilledButton.tonal(
                  onPressed: () => _sendClick('left'),
                  style: FilledButton.styleFrom(
                    padding: const EdgeInsets.symmetric(vertical: 16),
                    shape: const RoundedRectangleBorder(
                      borderRadius: BorderRadius.horizontal(
                        left: Radius.circular(26),
                        right: Radius.circular(10),
                      ),
                    ),
                  ),
                  child: const Text('Left'),
                ),
              ),
              const SizedBox(width: 4),
              Expanded(
                flex: 2,
                child: FilledButton.tonal(
                  onPressed: () => _sendClick('middle'),
                  style: FilledButton.styleFrom(
                    padding: const EdgeInsets.symmetric(vertical: 16),
                    shape: RoundedRectangleBorder(
                      borderRadius: BorderRadius.circular(10),
                    ),
                  ),
                  child: const Text('Mid'),
                ),
              ),
              const SizedBox(width: 4),
              Expanded(
                flex: 3,
                child: FilledButton.tonal(
                  onPressed: () => _sendClick('right'),
                  style: FilledButton.styleFrom(
                    padding: const EdgeInsets.symmetric(vertical: 16),
                    shape: const RoundedRectangleBorder(
                      borderRadius: BorderRadius.horizontal(
                        left: Radius.circular(10),
                        right: Radius.circular(26),
                      ),
                    ),
                  ),
                  child: const Text('Right'),
                ),
              ),
            ],
          ),

          const SizedBox(height: 10),

          // Seamless Keyboard Bar
          Row(
            children: [
              Expanded(
                child: TextField(
                  controller: _textController,
                  onSubmitted: (_) => _submitText(),
                  decoration: const InputDecoration(
                    hintText: 'Type on PC...',
                    isDense: true,
                  ),
                ),
              ),
              const SizedBox(width: 8),
              IconButton.filled(
                onPressed: _submitText,
                icon: const Icon(Icons.send_rounded, size: 20),
              ),
              const SizedBox(width: 4),
              IconButton.filledTonal(
                onPressed: () => _sendKey('Backspace'),
                icon: const Icon(Icons.backspace_outlined, size: 20),
              ),
              const SizedBox(width: 4),
              IconButton.filledTonal(
                onPressed: () => _sendKey('Return'),
                icon: const Icon(Icons.keyboard_return_rounded, size: 20),
              ),
            ],
          ),
        ],
      ),
    );
  }
}

class _DotGridPainter extends CustomPainter {
  final Color color;
  const _DotGridPainter({required this.color});

  @override
  void paint(Canvas canvas, Size size) {
    final paint = Paint()..color = color;
    const step = 28.0;
    for (double x = step; x < size.width - step / 2; x += step) {
      for (double y = step; y < size.height - step / 2; y += step) {
        canvas.drawCircle(Offset(x, y), 1.4, paint);
      }
    }
  }

  @override
  bool shouldRepaint(covariant _DotGridPainter old) => old.color != color;
}
