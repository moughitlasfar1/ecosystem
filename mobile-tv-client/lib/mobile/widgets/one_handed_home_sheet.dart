import 'dart:async';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import '../../core/theme_manager.dart';
import '../../core/ui_tokens.dart';

class HomeDevicePill {
  final String id; // 'pc' | 'phone' | 'tv'
  final String label;
  final bool connected;

  const HomeDevicePill({
    required this.id,
    required this.label,
    required this.connected,
  });
}

/// Thumb-friendly one-handed bottom sheet containing the 3 core zones:
/// 1. Device Strip (`CachyOS`, `Pixel 9`, `Smart TV`)
/// 2. Unified Media & Volume Card
/// 3. Recent Clipboard / Quick Drop (max 3 in-memory items)
class OneHandedHomeSheet extends StatefulWidget {
  final List<HomeDevicePill> devices;
  final String activeTarget;
  final ValueChanged<String> onSelectTarget;
  final Map<String, dynamic>? activeMedia;
  final bool activeOnline;
  final void Function(String action, {double? volume, int? positionMs})
      onMediaControl;
  final List<RecentClipboardItem> recentClipboard;
  final ValueChanged<RecentClipboardItem> onCopyClip;
  final ValueChanged<RecentClipboardItem> onSendClip;
  final VoidCallback onPushCurrentClipboard;
  final VoidCallback onOpenTouchpad;
  final VoidCallback onOpenRemote;
  final VoidCallback onOpenFiles;
  final VoidCallback onOpenDesk;
  final VoidCallback? onHandoff;
  final String? handoffLabel;

  const OneHandedHomeSheet({
    super.key,
    required this.devices,
    required this.activeTarget,
    required this.onSelectTarget,
    required this.activeMedia,
    required this.activeOnline,
    required this.onMediaControl,
    required this.recentClipboard,
    required this.onCopyClip,
    required this.onSendClip,
    required this.onPushCurrentClipboard,
    required this.onOpenTouchpad,
    required this.onOpenRemote,
    required this.onOpenFiles,
    required this.onOpenDesk,
    this.onHandoff,
    this.handoffLabel,
  });

  @override
  State<OneHandedHomeSheet> createState() => _OneHandedHomeSheetState();
}

class _OneHandedHomeSheetState extends State<OneHandedHomeSheet> {
  double? _dragVolume;
  double? _scrubPosMs;
  Timer? _ticker;
  int _basePosMs = 0;
  DateTime? _syncedAt;
  String _trackKey = '';

  @override
  void initState() {
    super.initState();
    _syncClock();
    _ticker = Timer.periodic(const Duration(seconds: 1), (_) {
      if (!mounted || _scrubPosMs != null) return;
      if (widget.activeMedia?['status'] == 'playing') {
        setState(() {});
      }
    });
  }

  @override
  void dispose() {
    _ticker?.cancel();
    super.dispose();
  }

  void _syncClock() {
    final m = widget.activeMedia;
    final key = '${widget.activeTarget}|${m?['player'] ?? ''}|${m?['title'] ?? ''}';
    final pos = (m?['position_ms'] as num?)?.toInt();
    final st = (m?['status'] as String?) ?? 'stopped';
    final changed = key != _trackKey;
    _trackKey = key;
    if (changed) _scrubPosMs = null;
    if (pos != null && pos >= 0) {
      _basePosMs = pos;
      _syncedAt = st == 'playing' ? DateTime.now() : null;
    } else if (changed) {
      _basePosMs = 0;
      _syncedAt = null;
    } else if (st != 'playing') {
      _syncedAt = null;
    }
  }

  int _livePosMs(Map<String, dynamic>? m, int durMs) {
    final st = (m?['status'] as String?) ?? 'stopped';
    var pos = _basePosMs;
    if (st == 'playing' && _syncedAt != null) {
      pos += DateTime.now().difference(_syncedAt!).inMilliseconds;
    }
    return pos.clamp(0, durMs);
  }

  static String _fmtMs(int ms) {
    final total = (ms < 0 ? 0 : ms) ~/ 1000;
    final m = total ~/ 60;
    final s = total % 60;
    return '$m:${s.toString().padLeft(2, '0')}';
  }

  @override
  void didUpdateWidget(covariant OneHandedHomeSheet oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.activeTarget != widget.activeTarget) {
      _dragVolume = null;
    }
    if (oldWidget.activeTarget != widget.activeTarget ||
        oldWidget.activeMedia != widget.activeMedia) {
      _syncClock();
    }
  }

  HomeDevicePill get _activePill {
    for (final d in widget.devices) {
      if (d.id == widget.activeTarget) return d;
    }
    return widget.devices.first;
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final pill = _activePill;
    final media = widget.activeMedia;
    final status = (media?['status'] as String?) ?? 'stopped';
    final isPlaying = status == 'playing';
    final isMuted = media?['muted'] == true;
    final rawTitle = (media?['title'] as String?)?.trim() ?? '';
    final rawArtist = (media?['artist'] as String?)?.trim() ?? '';
    final rawPlayer = (media?['player'] as String?)?.trim() ?? '';

    final titleText = (rawTitle.isNotEmpty && status != 'stopped')
        ? rawTitle
        : (widget.activeOnline ? 'Nothing playing' : '${pill.label} offline');
    final subtitleText = !widget.activeOnline
        ? 'Waiting to reconnect'
        : (rawTitle.isEmpty || status == 'stopped'
            ? '${pill.label} media ready'
            : [rawArtist, rawPlayer].where((s) => s.isNotEmpty).join(' · '));

    final rawVol = (media?['volume'] as num?)?.toDouble() ?? 0.5;
    final vol = (_dragVolume ?? rawVol).clamp(0.0, 1.0);
    final volPct = (vol * 100).round();
    final clipItems = widget.recentClipboard.take(3).toList();

    return Container(
      decoration: BoxDecoration(
        color: cs.surfaceContainerLow,
        borderRadius: const BorderRadius.vertical(top: Radius.circular(32)),
        border: Border(top: BorderSide(color: cs.cardBorder)),
      ),
      padding: const EdgeInsets.fromLTRB(16, 10, 16, 16),
      child: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
          Center(
            child: Container(
              width: 36,
              height: 4,
              decoration: BoxDecoration(
                color: cs.outlineVariant,
                borderRadius: BorderRadius.circular(999),
              ),
            ),
          ),
          const SizedBox(height: 12),

          // Zone 1: Device Strip (3 compact selectable pills)
          Container(
            padding: const EdgeInsets.all(4),
            decoration: BoxDecoration(
              color: cs.surfaceContainer,
              borderRadius: BorderRadius.circular(18),
              border: Border.all(color: cs.cardBorder),
            ),
            child: Row(
              children: [
                for (final d in widget.devices)
                  Expanded(
                    child: Semantics(
                      selected: d.id == widget.activeTarget,
                      button: true,
                      child: GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onTap: () {
                          HapticFeedback.selectionClick();
                          widget.onSelectTarget(d.id);
                        },
                        child: Container(
                          height: 40,
                          padding: const EdgeInsets.symmetric(horizontal: 8),
                          decoration: BoxDecoration(
                            color: d.id == widget.activeTarget
                                ? cs.cardSurface
                                : Colors.transparent,
                            borderRadius: BorderRadius.circular(14),
                          ),
                          child: Row(
                            mainAxisAlignment: MainAxisAlignment.center,
                            children: [
                              EcosystemStatusDot(connected: d.connected, size: 7),
                              const SizedBox(width: 6),
                              Flexible(
                                child: Text(
                                  d.label,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: TextStyle(
                                    fontSize: 12,
                                    fontWeight: d.id == widget.activeTarget
                                        ? FontWeight.w800
                                        : FontWeight.w600,
                                    color: d.id == widget.activeTarget
                                        ? cs.onSurface
                                        : cs.onSurfaceVariant,
                                  ),
                                ),
                              ),
                            ],
                          ),
                        ),
                      ),
                    ),
                  ),
              ],
            ),
          ),
          const SizedBox(height: 12),

          // Zone 2: Unified Media & Volume Card
          Container(
            padding: const EdgeInsets.fromLTRB(16, 14, 16, 10),
            decoration: BoxDecoration(
              color: cs.cardSurface,
              borderRadius: BorderRadius.circular(24),
              border: Border.all(color: cs.cardBorder),
            ),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            pill.label.toUpperCase(),
                            style: TextStyle(
                              fontSize: 10,
                              fontWeight: FontWeight.w800,
                              letterSpacing: 0.9,
                              color: cs.primary,
                            ),
                          ),
                          const SizedBox(height: 2),
                          Text(
                            titleText,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(
                              fontSize: 16,
                              fontWeight: FontWeight.w800,
                              color: cs.onSurface,
                            ),
                          ),
                          Text(
                            subtitleText,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(
                              fontSize: 12,
                              color: cs.onSurfaceVariant,
                            ),
                          ),
                        ],
                      ),
                    ),
                    const SizedBox(width: 10),
                    if (widget.onHandoff != null && status != 'stopped') ...[
                      ActionChip(
                        key: const Key('home_media_handoff_chip'),
                        visualDensity: VisualDensity.compact,
                        backgroundColor: cs.primaryContainer,
                        side: BorderSide.none,
                        avatar: Icon(
                          Icons.cast_connected_rounded,
                          size: 14,
                          color: cs.onPrimaryContainer,
                        ),
                        label: Text(
                          widget.handoffLabel ?? 'Handoff',
                          style: TextStyle(
                            fontSize: 11,
                            fontWeight: FontWeight.w800,
                            color: cs.onPrimaryContainer,
                          ),
                        ),
                        onPressed: () {
                          HapticFeedback.selectionClick();
                          widget.onHandoff?.call();
                        },
                      ),
                      const SizedBox(width: 8),
                    ],
                    Padding(
                      padding: const EdgeInsets.only(top: 6),
                      child: MiniEqualizerBars(
                        playing: isPlaying,
                        color: cs.primary,
                      ),
                    ),
                  ],
                ),
                const SizedBox(height: 8),
                if (widget.activeOnline &&
                    status != 'stopped' &&
                    ((media?['duration_ms'] as num?)?.toInt() ?? 0) > 0 &&
                    (media?['can_seek'] as bool? ?? true)) ...[
                  Builder(
                    builder: (context) {
                      final durMs = (media!['duration_ms'] as num).toInt();
                      final curMs = _scrubPosMs != null
                          ? _scrubPosMs!.round().clamp(0, durMs)
                          : _livePosMs(media, durMs);
                      return Column(
                        children: [
                          SliderTheme(
                            data: SliderTheme.of(context).copyWith(
                              trackHeight: 3,
                              overlayShape: const RoundSliderOverlayShape(
                                overlayRadius: 10,
                              ),
                              thumbShape: const RoundSliderThumbShape(
                                enabledThumbRadius: 6,
                              ),
                            ),
                            child: Slider(
                              min: 0.0,
                              max: durMs.toDouble(),
                              value: curMs.toDouble(),
                              onChanged: (v) => setState(() => _scrubPosMs = v),
                              onChangeEnd: (v) {
                                final targetMs = v.round();
                                setState(() {
                                  _scrubPosMs = null;
                                  _basePosMs = targetMs;
                                  _syncedAt =
                                      isPlaying ? DateTime.now() : null;
                                });
                                HapticFeedback.selectionClick();
                                widget.onMediaControl(
                                  'seek',
                                  positionMs: targetMs,
                                );
                              },
                            ),
                          ),
                          Padding(
                            padding: const EdgeInsets.symmetric(horizontal: 4),
                            child: Row(
                              mainAxisAlignment: MainAxisAlignment.spaceBetween,
                              children: [
                                Text(
                                  _fmtMs(curMs),
                                  maxLines: 1,
                                  softWrap: false,
                                  style: TextStyle(
                                    fontSize: 10,
                                    fontWeight: FontWeight.w700,
                                    fontFeatures: const [
                                      FontFeature.tabularFigures()
                                    ],
                                    color: cs.onSurfaceVariant,
                                  ),
                                ),
                                Text(
                                  _fmtMs(durMs),
                                  maxLines: 1,
                                  softWrap: false,
                                  style: TextStyle(
                                    fontSize: 10,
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
                        ],
                      );
                    },
                  ),
                  const SizedBox(height: 6),
                ],
                Row(
                  mainAxisAlignment: MainAxisAlignment.center,
                  children: [
                    _roundMediaBtn(
                      cs: cs,
                      icon: Icons.skip_previous_rounded,
                      tooltip: 'Previous',
                      enabled: widget.activeOnline,
                      onTap: () => widget.onMediaControl('previous'),
                    ),
                    const SizedBox(width: 16),
                    Material(
                      color: widget.activeOnline
                          ? cs.primary
                          : cs.surfaceContainerHighest,
                      borderRadius: BorderRadius.circular(18),
                      child: InkWell(
                        borderRadius: BorderRadius.circular(18),
                        onTap: widget.activeOnline
                            ? () {
                                HapticFeedback.selectionClick();
                                widget.onMediaControl('play_pause');
                              }
                            : null,
                        child: SizedBox(
                          width: 64,
                          height: 48,
                          child: Icon(
                            isPlaying
                                ? Icons.pause_rounded
                                : Icons.play_arrow_rounded,
                            size: 28,
                            color: widget.activeOnline
                                ? cs.onPrimary
                                : cs.onSurfaceVariant,
                          ),
                        ),
                      ),
                    ),
                    const SizedBox(width: 16),
                    _roundMediaBtn(
                      cs: cs,
                      icon: Icons.skip_next_rounded,
                      tooltip: 'Next',
                      enabled: widget.activeOnline,
                      onTap: () => widget.onMediaControl('next'),
                    ),
                  ],
                ),
                const SizedBox(height: 6),
                Row(
                  children: [
                    IconButton(
                      visualDensity: VisualDensity.compact,
                      tooltip: isMuted ? 'Unmute' : 'Mute',
                      onPressed: widget.activeOnline
                          ? () {
                              HapticFeedback.selectionClick();
                              widget.onMediaControl('volume_mute');
                            }
                          : null,
                      icon: Icon(
                        isMuted || volPct == 0
                            ? Icons.volume_off_rounded
                            : Icons.volume_up_rounded,
                        size: 20,
                        color: isMuted ? cs.tertiary : cs.onSurfaceVariant,
                      ),
                    ),
                    Expanded(
                      child: SliderTheme(
                        data: SliderTheme.of(context).copyWith(
                          trackHeight: 4,
                          thumbShape: const RoundSliderThumbShape(
                            enabledThumbRadius: 7,
                          ),
                        ),
                        child: Slider(
                          value: vol,
                          onChanged: widget.activeOnline
                              ? (v) => setState(() => _dragVolume = v)
                              : null,
                          onChangeEnd: widget.activeOnline
                              ? (v) {
                                  setState(() => _dragVolume = null);
                                  widget.onMediaControl('set_volume', volume: v);
                                }
                              : null,
                        ),
                      ),
                    ),
                    SizedBox(
                      width: 48,
                      child: Text(
                        isMuted ? 'Muted' : '$volPct%',
                        textAlign: TextAlign.right,
                        maxLines: 1,
                        softWrap: false,
                        style: TextStyle(
                          fontSize: 12,
                          fontWeight: FontWeight.w700,
                          fontFeatures: const [FontFeature.tabularFigures()],
                          color: cs.onSurfaceVariant,
                        ),
                      ),
                    ),
                  ],
                ),
              ],
            ),
          ),
          const SizedBox(height: 12),

          // Zone 3: Recent Clipboard / Quick Drop (max 3 in-memory items)
          Container(
            padding: const EdgeInsets.fromLTRB(14, 12, 14, 12),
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
                    Expanded(
                      child: Text(
                        'RECENT CLIPBOARD',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          fontSize: 10,
                          fontWeight: FontWeight.w800,
                          letterSpacing: 0.9,
                          color: cs.onSurfaceVariant,
                        ),
                      ),
                    ),
                    const SizedBox(width: 8),
                    Flexible(
                      child: TextButton.icon(
                        style: TextButton.styleFrom(
                          visualDensity: VisualDensity.compact,
                          padding: const EdgeInsets.symmetric(horizontal: 8),
                          minimumSize: const Size(0, 28),
                        ),
                        onPressed: widget.onPushCurrentClipboard,
                        icon: const Icon(Icons.content_paste_go_rounded, size: 15),
                        label: Text(
                          'Push · ${pill.label}',
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: const TextStyle(
                            fontSize: 11,
                            fontWeight: FontWeight.w700,
                          ),
                        ),
                      ),
                    ),
                  ],
                ),
                const SizedBox(height: 4),
                if (clipItems.isEmpty)
                  Padding(
                    padding: const EdgeInsets.symmetric(vertical: 12),
                    child: Text(
                      'Recent encrypted items appear here (memory only).',
                      textAlign: TextAlign.center,
                      style: TextStyle(
                        fontSize: 12,
                        color: cs.onSurfaceVariant,
                      ),
                    ),
                  )
                else
                  for (final item in clipItems) ...[
                    Container(
                      margin: const EdgeInsets.only(top: 6),
                      padding: const EdgeInsets.symmetric(
                        horizontal: 10,
                        vertical: 8,
                      ),
                      decoration: BoxDecoration(
                        color: cs.surfaceContainerLow,
                        borderRadius: BorderRadius.circular(14),
                      ),
                      child: Row(
                        children: [
                          Expanded(
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [
                                Text(
                                  formatClipPreview(item.text, maxChars: 30),
                                  maxLines: 1,
                                  style: TextStyle(
                                    fontSize: 12,
                                    fontWeight: FontWeight.w700,
                                    color: cs.onSurface,
                                  ),
                                ),
                                Text(
                                  item.source,
                                  style: TextStyle(
                                    fontSize: 10,
                                    color: cs.onSurfaceVariant,
                                  ),
                                ),
                              ],
                            ),
                          ),
                          const SizedBox(width: 6),
                          _clipActionChip(
                            label: 'Copy',
                            bg: cs.surfaceContainerHigh,
                            fg: cs.onSurface,
                            onTap: () => widget.onCopyClip(item),
                          ),
                          const SizedBox(width: 4),
                          _clipActionChip(
                            label: 'Send',
                            bg: cs.primaryContainer,
                            fg: cs.onPrimaryContainer,
                            onTap: () => widget.onSendClip(item),
                          ),
                        ],
                      ),
                    ),
                  ],
              ],
            ),
          ),
          const SizedBox(height: 12),

          // Compact secondary tool strip (Touchpad / Remote / Files / Desk)
          Row(
            children: [
              _toolPill(cs, Icons.mouse_rounded, 'Touchpad', widget.onOpenTouchpad),
              const SizedBox(width: 6),
              _toolPill(cs, Icons.tv_rounded, 'Remote', widget.onOpenRemote),
              const SizedBox(width: 6),
              _toolPill(cs, Icons.folder_outlined, 'Files', widget.onOpenFiles),
              const SizedBox(width: 6),
              _toolPill(cs, Icons.dashboard_customize_rounded, 'Desk', widget.onOpenDesk),
            ],
          ),
        ],
        ),
      ),
    );
  }

  Widget _roundMediaBtn({
    required ColorScheme cs,
    required IconData icon,
    required String tooltip,
    required bool enabled,
    required VoidCallback onTap,
  }) {
    return Material(
      color: cs.surfaceContainer,
      borderRadius: BorderRadius.circular(14),
      child: InkWell(
        borderRadius: BorderRadius.circular(14),
        onTap: enabled
            ? () {
                HapticFeedback.selectionClick();
                onTap();
              }
            : null,
        child: Tooltip(
          message: tooltip,
          child: SizedBox(
            width: 44,
            height: 44,
            child: Icon(
              icon,
              size: 24,
              color: enabled ? cs.onSurface : cs.onSurfaceVariant.withValues(alpha: 0.45),
            ),
          ),
        ),
      ),
    );
  }

  Widget _clipActionChip({
    required String label,
    required Color bg,
    required Color fg,
    required VoidCallback onTap,
  }) {
    return Material(
      color: bg,
      borderRadius: BorderRadius.circular(10),
      child: InkWell(
        borderRadius: BorderRadius.circular(10),
        onTap: () {
          HapticFeedback.selectionClick();
          onTap();
        },
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
          child: Text(
            label,
            style: TextStyle(
              fontSize: 11,
              fontWeight: FontWeight.w700,
              color: fg,
            ),
          ),
        ),
      ),
    );
  }

  Widget _toolPill(
    ColorScheme cs,
    IconData icon,
    String label,
    VoidCallback onTap,
  ) {
    return Expanded(
      child: Material(
        color: cs.cardSurface,
        borderRadius: BorderRadius.circular(14),
        child: InkWell(
          borderRadius: BorderRadius.circular(14),
          onTap: () {
            HapticFeedback.selectionClick();
            onTap();
          },
          child: Padding(
            padding: const EdgeInsets.symmetric(vertical: 9),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                Icon(icon, size: 18, color: cs.onSurfaceVariant),
                const SizedBox(height: 2),
                Text(
                  label,
                  maxLines: 1,
                  style: TextStyle(
                    fontSize: 10,
                    fontWeight: FontWeight.w700,
                    color: cs.onSurfaceVariant,
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
