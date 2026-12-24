import 'package:flutter/material.dart';

/// Shared minimal motion tokens:
/// - Fast controls <= 160ms, sheets/drawers <= 220ms
/// - Always ease-out (`cubic-bezier(0.22, 1, 0.36, 1)`), never ease-in
/// - Animate transform and opacity only; never scale(0)
const Duration kMotionFast = Duration(milliseconds: 160);
const Duration kMotionSheet = Duration(milliseconds: 220);
const Curve kEaseOut = Cubic(0.22, 1.0, 0.36, 1.0);

const Color kStatusConnected = Color(0xFF22C55E);
const Color kStatusDiscovering = Color(0xFFF59E0B);

final RegExp _numericOrPctRe = RegExp(r'^[\s+-]*\d[\d.,\s]*%?$');

/// Truncates filenames, URLs, and cryptographic hashes in the middle
/// (e.g., `ecosystem…v1.9.apk`, `ed25519…8f4c.pub`). Never truncates numbers or percentages.
String middleTruncate(String value, {int maxChars = 28}) {
  final raw = value.trim();
  if (raw.isEmpty || raw.length <= maxChars || _numericOrPctRe.hasMatch(raw)) {
    return raw;
  }
  final budget = maxChars < 9 ? 8 : maxChars - 1;

  final lastSlash =
      raw.lastIndexOf('/') > raw.lastIndexOf('\\') ? raw.lastIndexOf('/') : raw.lastIndexOf('\\');
  final basename = lastSlash >= 0 ? raw.substring(lastSlash + 1) : raw;
  final dotIdx = basename.lastIndexOf('.');
  if (dotIdx > 0 && dotIdx < basename.length - 1 && basename.length - dotIdx <= 8) {
    final ext = basename.substring(dotIdx);
    final rawTail = (budget * 0.38).floor();
    final minTail = ext.length + 3;
    final maxTail = budget - 4;
    final tailLen = (rawTail < minTail ? minTail : rawTail).clamp(4, maxTail);
    final headLen = budget - tailLen;
    return '${raw.substring(0, headLen)}…${raw.substring(raw.length - tailLen)}';
  }

  final headLen = (budget * 0.56).ceil();
  final tailLen = budget - headLen;
  return '${raw.substring(0, headLen)}…${raw.substring(raw.length - tailLen)}';
}

/// Formats clipboard text for compact preview, applying middle truncation
/// to URLs, file paths, or long unbroken tokens (hashes/filenames).
String formatClipPreview(String text, {int maxChars = 34}) {
  final clean = text.replaceAll(RegExp(r'\s+'), ' ').trim();
  if (clean.isEmpty || clean.length <= maxChars) return clean;
  final looksLikePathOrToken = clean.startsWith('http://') ||
      clean.startsWith('https://') ||
      clean.startsWith('/') ||
      clean.startsWith('~/') ||
      clean.startsWith('file://') ||
      !clean.contains(' ');
  if (looksLikePathOrToken) {
    return middleTruncate(clean, maxChars: maxChars);
  }
  final parts = clean
      .split(' ')
      .map((part) => part.length >= 22 ? middleTruncate(part, maxChars: 20) : part)
      .toList();
  final joined = parts.join(' ');
  return joined.length <= maxChars ? joined : middleTruncate(joined, maxChars: maxChars);
}

class RecentClipboardItem {
  final String id;
  final String text;
  final String source;
  final int timestamp;

  const RecentClipboardItem({
    required this.id,
    required this.text,
    required this.source,
    required this.timestamp,
  });
}

/// Strictly in-memory bounded ring buffer for recent encrypted clipboard items.
/// Never logs clipboard text or persists plaintext to disk/SharedPreferences.
class InMemoryClipboardRingBuffer {
  final int maxItems;
  final List<RecentClipboardItem> _items = [];
  int _seq = 0;

  InMemoryClipboardRingBuffer({this.maxItems = 3});

  List<RecentClipboardItem> get items => List.unmodifiable(_items);

  void push(String text, {required String source, int? timestamp}) {
    final trimmed = text.trim();
    if (trimmed.isEmpty) return;
    _items.removeWhere((item) => item.text == text);
    _seq += 1;
    _items.insert(
      0,
      RecentClipboardItem(
        id: 'clip-$_seq',
        text: text,
        source: source,
        timestamp: timestamp ?? DateTime.now().millisecondsSinceEpoch,
      ),
    );
    if (_items.length > maxItems) {
      _items.removeRange(maxItems, _items.length);
    }
  }

  void clear() {
    _items.clear();
  }
}

/// Subtle connection status dot: solid green when connected, pulsing amber when discovering.
/// Uses opacity + scale(0.95 -> 1.0) only (never scale(0)).
class EcosystemStatusDot extends StatefulWidget {
  final bool connected;
  final double size;

  const EcosystemStatusDot({
    super.key,
    required this.connected,
    this.size = 9,
  });

  @override
  State<EcosystemStatusDot> createState() => _EcosystemStatusDotState();
}

class _EcosystemStatusDotState extends State<EcosystemStatusDot>
    with SingleTickerProviderStateMixin {
  late final AnimationController _controller;
  late final Animation<double> _opacity;
  late final Animation<double> _scale;

  @override
  void initState() {
    super.initState();
    _controller = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 1100),
    );
    final curved = CurvedAnimation(parent: _controller, curve: kEaseOut);
    _opacity = Tween<double>(begin: 0.45, end: 1.0).animate(curved);
    _scale = Tween<double>(begin: 0.95, end: 1.0).animate(curved);
    if (!widget.connected) {
      _controller.repeat(reverse: true);
    }
  }

  @override
  void didUpdateWidget(covariant EcosystemStatusDot oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.connected != widget.connected) {
      if (widget.connected) {
        _controller.stop();
        _controller.value = 1.0;
      } else {
        _controller.repeat(reverse: true);
      }
    }
  }

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final dot = Container(
      width: widget.size,
      height: widget.size,
      decoration: BoxDecoration(
        shape: BoxShape.circle,
        color: widget.connected ? kStatusConnected : kStatusDiscovering,
      ),
    );
    if (widget.connected) return dot;
    return FadeTransition(
      opacity: _opacity,
      child: ScaleTransition(
        scale: _scale,
        child: dot,
      ),
    );
  }
}

/// Subtle 3-bar equalizer animated strictly with `Transform.scale(scaleY: ...)`.
class MiniEqualizerBars extends StatefulWidget {
  final bool playing;
  final Color color;
  final double height;

  const MiniEqualizerBars({
    super.key,
    required this.playing,
    required this.color,
    this.height = 18,
  });

  @override
  State<MiniEqualizerBars> createState() => _MiniEqualizerBarsState();
}

class _MiniEqualizerBarsState extends State<MiniEqualizerBars>
    with SingleTickerProviderStateMixin {
  late final AnimationController _controller;

  @override
  void initState() {
    super.initState();
    _controller = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 780),
    );
    if (widget.playing) {
      _controller.repeat(reverse: true);
    }
  }

  @override
  void didUpdateWidget(covariant MiniEqualizerBars oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.playing != widget.playing) {
      if (widget.playing) {
        _controller.repeat(reverse: true);
      } else {
        _controller.stop();
        _controller.value = 0.0;
      }
    }
  }

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  double _barScale(double t, double phase) {
    if (!widget.playing) return 0.28;
    final shifted = (t + phase) % 1.0;
    final tri = shifted < 0.5 ? shifted * 2.0 : (1.0 - shifted) * 2.0;
    return 0.28 + (tri * 0.72);
  }

  @override
  Widget build(BuildContext context) {
    return AnimatedBuilder(
      animation: _controller,
      builder: (_, __) {
        final v = _controller.value;
        final scales = [
          _barScale(v, 0.0),
          _barScale(v, 0.36),
          _barScale(v, 0.68),
        ];
        return Opacity(
          opacity: widget.playing ? 1.0 : 0.35,
          child: SizedBox(
            height: widget.height,
            child: Row(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.end,
              children: [
                for (var i = 0; i < 3; i++) ...[
                  Transform.scale(
                    scaleY: scales[i],
                    alignment: Alignment.bottomCenter,
                    child: Container(
                      width: 3,
                      height: widget.height,
                      decoration: BoxDecoration(
                        color: widget.color,
                        borderRadius: BorderRadius.circular(999),
                      ),
                    ),
                  ),
                  if (i < 2) const SizedBox(width: 3),
                ],
              ],
            ),
          ),
        );
      },
    );
  }
}
