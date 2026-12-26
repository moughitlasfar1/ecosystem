import 'dart:async';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import '../core/protocol.dart';
import '../core/theme_manager.dart';
import '../core/ws_client.dart';

/// Material 3 Expressive Phone Trackpad matching Phone.dc.html:
/// - Sculpted 44px white dotted surface (#E8C9BD dots at 22px pitch)
/// - Interactive right-edge peach scroll rail (#FFDBD0 track + #A63B1F thumb)
/// - Asymmetric 72px Left (#A63B1F) & Right (#FFDBD0) pill buttons (36px/12px radii)
/// - Leading-edge + 8ms (~120Hz) delta coalescing for ultra-snappy Wayland cursor & 2-finger scroll
class TouchpadScreen extends StatefulWidget {
  final String deviceId;
  final EcosystemWsClient wsClient;
  final EcosystemWsClient? tvWsClient;
  final bool pcConnected;
  final bool tvConnected;
  final String initialTarget;
  final ValueChanged<String>? onTargetChanged;
  final Future<bool> Function(EcosystemMessage msg, {required String target})?
      onSendMessage;
  final bool showKeyboardBar;
  final VoidCallback? onCloseKeyboard;
  final double bottomPadding;

  const TouchpadScreen({
    super.key,
    required this.deviceId,
    required this.wsClient,
    this.tvWsClient,
    this.pcConnected = true,
    this.tvConnected = false,
    this.initialTarget = 'pc',
    this.onTargetChanged,
    this.onSendMessage,
    this.showKeyboardBar = false,
    this.onCloseKeyboard,
    this.bottomPadding = 0.0,
  });

  @override
  State<TouchpadScreen> createState() => _TouchpadScreenState();
}

class _TouchpadScreenState extends State<TouchpadScreen> {
  final TextEditingController _textController = TextEditingController();
  final FocusNode _keyboardFocus = FocusNode();
  late String _target;
  double _sensitivity = 1.8;
  bool _naturalScroll = true;
  bool _showControls = false;
  bool _isTouching = false;
  bool _isDraggingRail = false;
  bool _leftDragLocked = false;
  double _railThumbFraction = 0.08; // 0.0 (top) .. 1.0 (bottom)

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

  @override
  void initState() {
    super.initState();
    _target = widget.initialTarget == 'tv' ? 'tv' : 'pc';
  }

  EcosystemWsClient get _activeClient =>
      _target == 'tv' ? (widget.tvWsClient ?? widget.wsClient) : widget.wsClient;

  String? get _wireTarget => _target == 'tv' ? 'tv' : null;

  void _dispatchMessage(EcosystemMessage msg) {
    final cb = widget.onSendMessage;
    if (cb != null) {
      unawaited(cb(msg, target: _target));
      return;
    }
    _activeClient.send(msg);
  }

  void _setTarget(String next) {
    if (_target == next) return;
    HapticFeedback.selectionClick();
    _flushTimer?.cancel();
    _flushTimer = null;
    _flushDeltas();
    if (_leftDragLocked) {
      _dispatchMessage(
        EcosystemMessage.mouseClick(
          widget.deviceId,
          button: 'left',
          state: 'up',
          target: _wireTarget,
        ),
      );
      _leftDragLocked = false;
    }
    setState(() => _target = next);
    widget.onTargetChanged?.call(next);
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

  @override
  void didUpdateWidget(covariant TouchpadScreen oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.showKeyboardBar && !oldWidget.showKeyboardBar) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) _keyboardFocus.requestFocus();
      });
    } else if (!widget.showKeyboardBar && oldWidget.showKeyboardBar) {
      _keyboardFocus.unfocus();
    }
  }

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
      _dispatchMessage(
        EcosystemMessage.mouseMove(
          widget.deviceId,
          _pendingMoveDx,
          _pendingMoveDy,
          target: _wireTarget,
        ),
      );
      _pendingMoveDx = 0;
      _pendingMoveDy = 0;
    }
    if (_pendingScrollDx.abs() > 0.01 || _pendingScrollDy.abs() > 0.01) {
      _dispatchMessage(
        EcosystemMessage.mouseScroll(
          widget.deviceId,
          _pendingScrollDy,
          dx: _pendingScrollDx,
          target: _wireTarget,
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
    _dispatchMessage(
      EcosystemMessage.mouseClick(
        widget.deviceId,
        button: button,
        state: state,
        target: _wireTarget,
      ),
    );
  }

  void _handleLeftTap() {
    if (_leftDragLocked) {
      _sendClick('left', state: 'up');
      setState(() => _leftDragLocked = false);
    } else {
      _sendClick('left');
    }
  }

  void _handleLeftLongPress() {
    HapticFeedback.heavyImpact();
    _sendClick('left', state: 'down');
    setState(() => _leftDragLocked = true);
  }

  void _sendKey(String key) {
    HapticFeedback.lightImpact();
    _dispatchMessage(
      EcosystemMessage.keyAction(
        widget.deviceId,
        key,
        target: _wireTarget,
      ),
    );
  }

  void _submitText() {
    final text = _textController.text;
    if (text.isEmpty) return;
    HapticFeedback.lightImpact();
    _dispatchMessage(
      EcosystemMessage.textInput(
        widget.deviceId,
        text,
        target: _wireTarget,
      ),
    );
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
        if (_maxFingersInGesture >= 3) {
          _sendClick('middle');
        } else if (_maxFingersInGesture == 2) {
          _sendClick('right');
        } else if (_maxFingersInGesture == 1) {
          _handleLeftTap();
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
    _keyboardFocus.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;

    return Column(
      children: [
        // Main 44px White Dotted Touchpad Surface + Interactive Scroll Rail
        Expanded(
          child: AnimatedContainer(
            duration: const Duration(milliseconds: 220),
            curve: Curves.easeOutCubic,
            width: double.infinity,
            decoration: BoxDecoration(
              color: cs.cardSurface,
              borderRadius: BorderRadius.circular(44),
              border: Border.all(color: cs.cardBorder),
              boxShadow: [
                BoxShadow(
                  color: cs.primary.withValues(alpha: _isTouching ? 0.14 : 0.06),
                  blurRadius: _isTouching ? 24 : 18,
                  offset: const Offset(0, 8),
                ),
              ],
            ),
            child: ClipRRect(
              borderRadius: BorderRadius.circular(44),
              child: Stack(
                children: [
                  // Touch surface excluding the right scroll rail hit zone
                  Positioned.fill(
                    child: Listener(
                      behavior: HitTestBehavior.opaque,
                      onPointerDown: _onPointerDown,
                      onPointerMove: _onPointerMove,
                      onPointerUp: (e) =>
                          _onPointerUpOrCancel(e.pointer, cancelled: false),
                      onPointerCancel: (e) =>
                          _onPointerUpOrCancel(e.pointer, cancelled: true),
                      child: Stack(
                        children: [
                          Positioned.fill(
                            child: CustomPaint(
                              painter: _DotGridPainter(
                                color: cs.outlineVariant,
                              ),
                            ),
                          ),
                          Center(
                            child: Padding(
                              padding: const EdgeInsets.only(right: 22),
                              child: AnimatedOpacity(
                                duration: const Duration(milliseconds: 200),
                                opacity: (_isTouching || _isDraggingRail) ? 0.22 : 1.0,
                                child: Column(
                                  mainAxisSize: MainAxisSize.min,
                                  children: [
                                    Text(
                                      _target == 'tv' ? 'TV Mouse' : 'Touchpad',
                                      style: TextStyle(
                                        fontSize: 26,
                                        fontWeight: FontWeight.w900,
                                        letterSpacing: -0.6,
                                        color: cs.onSurface,
                                      ),
                                    ),
                                    const SizedBox(height: 4),
                                    Text(
                                      _target == 'tv'
                                          ? 'Tap = Click · Right = Back · 2 fingers = Scroll'
                                          : 'Two fingers to scroll',
                                      textAlign: TextAlign.center,
                                      style: TextStyle(
                                        fontSize: 13,
                                        fontWeight: FontWeight.w600,
                                        color: cs.onSurfaceVariant,
                                      ),
                                    ),
                                  ],
                                ),
                              ),
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),

                  // Subtle top-left Tune trigger + optional TV Hide Cursor button
                  Positioned(
                    top: 16,
                    left: 16,
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Material(
                          color: _showControls
                              ? cs.primary
                              : cs.surfaceContainerLow,
                          borderRadius: BorderRadius.circular(18),
                          child: InkWell(
                            borderRadius: BorderRadius.circular(18),
                            onTap: () {
                              HapticFeedback.selectionClick();
                              setState(() => _showControls = !_showControls);
                            },
                            child: SizedBox(
                              width: 38,
                              height: 38,
                              child: Icon(
                                _showControls ? Icons.close_rounded : Icons.tune_rounded,
                                size: 19,
                                color: _showControls
                                    ? cs.onPrimary
                                    : cs.primary,
                              ),
                            ),
                          ),
                        ),
                        if (_target == 'tv') ...[
                          const SizedBox(width: 8),
                          Material(
                            color: cs.surfaceContainerLow,
                            borderRadius: BorderRadius.circular(18),
                            child: InkWell(
                              key: const Key('touchpad_hide_tv_cursor'),
                              borderRadius: BorderRadius.circular(18),
                              onTap: _hideTvCursor,
                              child: Padding(
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 10,
                                  vertical: 9,
                                ),
                                child: Row(
                                  mainAxisSize: MainAxisSize.min,
                                  children: [
                                    Icon(
                                      Icons.visibility_off_outlined,
                                      size: 16,
                                      color: cs.primary,
                                    ),
                                    const SizedBox(width: 4),
                                    Text(
                                      'Hide',
                                      style: TextStyle(
                                        fontSize: 12,
                                        fontWeight: FontWeight.w800,
                                        color: cs.onSurface,
                                      ),
                                    ),
                                  ],
                                ),
                              ),
                            ),
                          ),
                        ],
                      ],
                    ),
                  ),

                  if (widget.tvWsClient != null)
                    Positioned(
                      top: 16,
                      right: 16,
                      child: Container(
                        padding: const EdgeInsets.all(3),
                        decoration: BoxDecoration(
                          color: cs.surfaceContainerLow,
                          borderRadius: BorderRadius.circular(999),
                          border: Border.all(color: cs.cardBorder),
                        ),
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            _targetPillButton(
                              key: const Key('touchpad_target_pc'),
                              label: 'PC',
                              selected: _target == 'pc',
                              cs: cs,
                              onTap: () => _setTarget('pc'),
                            ),
                            _targetPillButton(
                              key: const Key('touchpad_target_tv'),
                              label: 'TV',
                              selected: _target == 'tv',
                              cs: cs,
                              onTap: () => _setTarget('tv'),
                            ),
                          ],
                        ),
                      ),
                    ),

                  // Expressive Right-Edge Scroll Rail
                  Positioned(
                    right: 14,
                    top: widget.tvWsClient != null ? 68 : 28,
                    bottom: 28,
                    width: 26,
                    child: LayoutBuilder(
                      builder: (context, constraints) {
                        const thumbH = 56.0;
                        const pad = 8.0;
                        final trackTravel =
                            (constraints.maxHeight - thumbH - pad * 2).clamp(1.0, 2000.0);
                        final topOffset = pad + _railThumbFraction * trackTravel;
                        return GestureDetector(
                          behavior: HitTestBehavior.opaque,
                          onVerticalDragStart: (_) {
                            HapticFeedback.selectionClick();
                            setState(() => _isDraggingRail = true);
                          },
                          onVerticalDragUpdate: (details) {
                            final dy = details.delta.dy;
                            _queueScroll(0, dy * 1.45);
                            setState(() {
                              _railThumbFraction =
                                  (_railThumbFraction + dy / trackTravel).clamp(0.0, 1.0);
                            });
                          },
                          onVerticalDragEnd: (_) {
                            _flushTimer?.cancel();
                            _flushTimer = null;
                            _flushDeltas();
                            setState(() => _isDraggingRail = false);
                          },
                          onVerticalDragCancel: () {
                            setState(() => _isDraggingRail = false);
                          },
                          child: Container(
                            decoration: BoxDecoration(
                              color: cs.primaryContainer,
                              borderRadius: BorderRadius.circular(13),
                            ),
                            child: Stack(
                              children: [
                                AnimatedPositioned(
                                  duration: Duration(
                                    milliseconds: _isDraggingRail ? 16 : 240,
                                  ),
                                  curve: Curves.easeOutCubic,
                                  left: 8,
                                  right: 8,
                                  top: topOffset,
                                  height: thumbH,
                                  child: Container(
                                    decoration: BoxDecoration(
                                      color: cs.primary,
                                      borderRadius: BorderRadius.circular(5),
                                    ),
                                  ),
                                ),
                              ],
                            ),
                          ),
                        );
                      },
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),

        // Collapsible Speed & Natural Scroll bar
        AnimatedSize(
          duration: const Duration(milliseconds: 220),
          curve: Curves.easeOutBack,
          child: _showControls
              ? Padding(
                  padding: const EdgeInsets.only(top: 10),
                  child: Container(
                    padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 6),
                    decoration: BoxDecoration(
                      color: cs.cardSurface,
                      borderRadius: BorderRadius.circular(24),
                      border: Border.all(color: cs.cardBorder),
                    ),
                    child: Row(
                      children: [
                        Text(
                          'Speed',
                          style: TextStyle(
                            fontSize: 13,
                            fontWeight: FontWeight.w800,
                            color: cs.onSurfaceVariant,
                          ),
                        ),
                        Expanded(
                          child: Slider(
                            value: _sensitivity,
                            min: 0.6,
                            max: 4.0,
                            activeColor: cs.primary,
                            inactiveColor: cs.primaryContainer,
                            onChanged: (v) => setState(() => _sensitivity = v),
                          ),
                        ),
                        FilterChip(
                          label: const Text(
                            'Natural',
                            style: TextStyle(fontWeight: FontWeight.w700, fontSize: 12),
                          ),
                          selected: _naturalScroll,
                          selectedColor: cs.primaryContainer,
                          checkmarkColor: cs.primary,
                          onSelected: (v) => setState(() => _naturalScroll = v),
                        ),
                      ],
                    ),
                  ),
                )
              : const SizedBox.shrink(),
        ),

        // Collapsible Keyboard Input Bar
        AnimatedSize(
          duration: const Duration(milliseconds: 240),
          curve: Curves.easeOutBack,
          child: widget.showKeyboardBar
              ? Padding(
                  padding: const EdgeInsets.only(top: 10),
                  child: Container(
                    padding: const EdgeInsets.fromLTRB(12, 6, 8, 6),
                    decoration: BoxDecoration(
                      color: cs.cardSurface,
                      borderRadius: BorderRadius.circular(28),
                      border: Border.all(color: cs.cardBorder),
                      boxShadow: [
                        BoxShadow(
                          color: cs.primary.withValues(alpha: 0.08),
                          blurRadius: 14,
                          offset: const Offset(0, 4),
                        ),
                      ],
                    ),
                    child: Row(
                      children: [
                        Expanded(
                          child: TextField(
                            controller: _textController,
                            focusNode: _keyboardFocus,
                            onSubmitted: (_) => _submitText(),
                            style: TextStyle(
                              fontWeight: FontWeight.w700,
                              color: cs.onSurface,
                            ),
                            decoration: InputDecoration(
                              hintText: _target == 'tv'
                                  ? 'Type on Android TV...'
                                  : 'Type on PC...',
                              hintStyle: TextStyle(color: cs.onSurfaceVariant),
                              border: InputBorder.none,
                              enabledBorder: InputBorder.none,
                              focusedBorder: InputBorder.none,
                              filled: false,
                              isDense: true,
                              contentPadding: const EdgeInsets.symmetric(
                                horizontal: 8,
                                vertical: 10,
                              ),
                            ),
                          ),
                        ),
                        IconButton(
                          onPressed: _submitText,
                          style: IconButton.styleFrom(
                            backgroundColor: cs.primary,
                            foregroundColor: cs.onPrimary,
                          ),
                          icon: const Icon(Icons.send_rounded, size: 19),
                        ),
                        const SizedBox(width: 4),
                        IconButton(
                          onPressed: () => _sendKey('Backspace'),
                          style: IconButton.styleFrom(
                            backgroundColor: cs.primaryContainer,
                            foregroundColor: cs.onPrimaryContainer,
                          ),
                          icon: const Icon(Icons.backspace_outlined, size: 19),
                        ),
                        const SizedBox(width: 4),
                        IconButton(
                          onPressed: () => _sendKey('Return'),
                          style: IconButton.styleFrom(
                            backgroundColor: cs.primaryContainer,
                            foregroundColor: cs.onPrimaryContainer,
                          ),
                          icon: const Icon(Icons.keyboard_return_rounded, size: 19),
                        ),
                      ],
                    ),
                  ),
                )
              : const SizedBox.shrink(),
        ),

        const SizedBox(height: 16),

        // Split 72px Asymmetric Expressive Left / Right Click Buttons
        Row(
          children: [
            Expanded(
              child: _ExpressiveClickButton(
                label: _leftDragLocked ? 'Drag (Tap to Drop)' : 'Left',
                background: cs.primary,
                foreground: cs.onPrimary,
                borderRadius: const BorderRadius.only(
                  topLeft: Radius.circular(36),
                  bottomLeft: Radius.circular(36),
                  topRight: Radius.circular(12),
                  bottomRight: Radius.circular(12),
                ),
                onTap: _handleLeftTap,
                onLongPress: _handleLeftLongPress,
              ),
            ),
            const SizedBox(width: 4),
            Expanded(
              child: _ExpressiveClickButton(
                label: _target == 'tv' ? 'Right · Back' : 'Right',
                background: cs.primaryContainer,
                foreground: cs.onPrimaryContainer,
                borderRadius: const BorderRadius.only(
                  topLeft: Radius.circular(12),
                  bottomLeft: Radius.circular(12),
                  topRight: Radius.circular(36),
                  bottomRight: Radius.circular(36),
                ),
                onTap: () => _sendClick('right'),
                onLongPress: () => _sendClick('middle'),
              ),
            ),
          ],
        ),
        if (widget.bottomPadding > 0) SizedBox(height: widget.bottomPadding),
      ],
    );
  }

  Widget _targetPillButton({
    required Key key,
    required String label,
    required bool selected,
    required ColorScheme cs,
    required VoidCallback onTap,
  }) {
    return Material(
      key: key,
      color: selected ? cs.primary : Colors.transparent,
      borderRadius: BorderRadius.circular(999),
      child: InkWell(
        borderRadius: BorderRadius.circular(999),
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
          child: Text(
            label,
            style: TextStyle(
              fontSize: 12,
              fontWeight: FontWeight.w900,
              color: selected ? cs.onPrimary : cs.onSurfaceVariant,
            ),
          ),
        ),
      ),
    );
  }
}

class _ExpressiveClickButton extends StatefulWidget {
  final String label;
  final Color background;
  final Color foreground;
  final BorderRadius borderRadius;
  final VoidCallback onTap;
  final VoidCallback? onLongPress;

  const _ExpressiveClickButton({
    required this.label,
    required this.background,
    required this.foreground,
    required this.borderRadius,
    required this.onTap,
    this.onLongPress,
  });

  @override
  State<_ExpressiveClickButton> createState() => _ExpressiveClickButtonState();
}

class _ExpressiveClickButtonState extends State<_ExpressiveClickButton> {
  bool _pressed = false;

  @override
  Widget build(BuildContext context) {
    return AnimatedScale(
      scale: _pressed ? 0.965 : 1.0,
      duration: const Duration(milliseconds: 120),
      curve: Curves.easeOutBack,
      child: Material(
        color: widget.background,
        borderRadius: widget.borderRadius,
        child: InkWell(
          borderRadius: widget.borderRadius,
          onTapDown: (_) => setState(() => _pressed = true),
          onTapUp: (_) => setState(() => _pressed = false),
          onTapCancel: () => setState(() => _pressed = false),
          onTap: widget.onTap,
          onLongPress: widget.onLongPress,
          child: SizedBox(
            height: 72,
            child: Center(
              child: Text(
                widget.label,
                style: TextStyle(
                  fontSize: 20,
                  fontWeight: FontWeight.w900,
                  letterSpacing: -0.3,
                  color: widget.foreground,
                ),
              ),
            ),
          ),
        ),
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
    const step = 22.0;
    for (double x = 14.0; x < size.width - 10; x += step) {
      for (double y = 14.0; y < size.height - 10; y += step) {
        canvas.drawCircle(Offset(x, y), 1.5, paint);
      }
    }
  }

  @override
  bool shouldRepaint(covariant _DotGridPainter old) => old.color != color;
}
