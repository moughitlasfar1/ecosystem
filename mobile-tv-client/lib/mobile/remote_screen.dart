import 'dart:convert';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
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
        bgValue: (json['bgValue'] as num?)?.toInt() ?? 0xFF1F3B6E,
        fgValue: (json['fgValue'] as num?)?.toInt() ?? 0xFFD3E3FD,
      );
}

/// Pixel Material 3 Expressive Smart TV Remote following Tesler's Law:
/// - Clean hero ergonomics: sculpted circular D-Pad, plump VOL/CH pill rockers,
///   prominent Back / Home / Voice / Mute / Play-Pause, and tonal favorite TV app pills
/// - Progressive disclosure: Numpad (123) and extended media transport expand on 1 tap
class RemoteScreen extends StatefulWidget {
  final String deviceId;
  final EcosystemWsClient wsClient;

  const RemoteScreen({
    super.key,
    required this.deviceId,
    required this.wsClient,
  });

  @override
  State<RemoteScreen> createState() => _RemoteScreenState();
}

class _RemoteScreenState extends State<RemoteScreen> {
  static const _storage = FlutterSecureStorage();
  static const _shortcutsKey = 'ecosystem_tv_app_shortcuts_v2';

  static const List<_AppShortcut> _defaultShortcuts = [
    _AppShortcut(
      name: 'YouTube',
      packageName: 'com.google.android.youtube.tv',
      bgValue: 0xFF4A1B1B,
      fgValue: 0xFFFFB4AB,
    ),
    _AppShortcut(
      name: 'Netflix',
      packageName: 'com.netflix.ninja',
      bgValue: 0xFF4E1920,
      fgValue: 0xFFFFB3B8,
    ),
    _AppShortcut(
      name: 'Prime',
      packageName: 'com.amazon.amazonvideo.livingroom',
      bgValue: 0xFF11354D,
      fgValue: 0xFF9CD3FF,
    ),
    _AppShortcut(
      name: 'Shahid',
      packageName: 'net.mbc.shahidTV',
      bgValue: 0xFF123829,
      fgValue: 0xFF8CE6B8,
    ),
    _AppShortcut(
      name: 'Stremio',
      packageName: 'com.stremio.one',
      bgValue: 0xFF2E1F4D,
      fgValue: 0xFFD6BCFF,
    ),
    _AppShortcut(
      name: 'Spotify',
      packageName: 'com.spotify.tv.android',
      bgValue: 0xFF153821,
      fgValue: 0xFF96EEAD,
    ),
    _AppShortcut(
      name: 'SmartFlix',
      packageName: 'com.iptvsmartflixplayer',
      bgValue: 0xFF422D12,
      fgValue: 0xFFFFD08A,
    ),
    _AppShortcut(
      name: 'YTV Pro',
      packageName: 'com.ytv.pronew',
      bgValue: 0xFF1A2F52,
      fgValue: 0xFFADC8FF,
    ),
    _AppShortcut(
      name: 'Play Store',
      packageName: 'com.android.vending',
      bgValue: 0xFF123836,
      fgValue: 0xFF8BE8E0,
    ),
    _AppShortcut(
      name: 'Settings',
      packageName: 'com.android.tv.settings',
      bgValue: 0xFF272F3D,
      fgValue: 0xFFCFD7E6,
    ),
  ];

  List<_AppShortcut> _shortcuts = List.of(_defaultShortcuts);
  bool _showNumpad = false; // Tesler's Law: clean by default, 1 tap to expand

  @override
  void initState() {
    super.initState();
    _loadShortcuts();
  }

  Future<void> _loadShortcuts() async {
    final raw = await _storage.read(key: _shortcutsKey);
    if (raw == null || raw.isEmpty) return;
    try {
      final list = (jsonDecode(raw) as List)
          .map((e) => _AppShortcut.fromJson(Map<String, dynamic>.from(e as Map)))
          .toList();
      if (list.isNotEmpty && mounted) {
        setState(() => _shortcuts = list);
      }
    } catch (_) {}
  }

  Future<void> _saveShortcuts() async {
    final raw = jsonEncode(_shortcuts.map((s) => s.toJson()).toList());
    await _storage.write(key: _shortcutsKey, value: raw);
  }

  void _sendKey(String key) {
    HapticFeedback.lightImpact();
    widget.wsClient.send(EcosystemMessage.keyAction(widget.deviceId, key));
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
        bgValue: 0xFF1F3B6E,
        fgValue: 0xFFD3E3FD,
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
    final cs = Theme.of(context).colorScheme;

    return SingleChildScrollView(
      padding: const EdgeInsets.fromLTRB(16, 8, 16, 20),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          // Tonal Favorite Apps Strip
          SizedBox(
            height: 44,
            child: ListView.separated(
              scrollDirection: Axis.horizontal,
              itemCount: _shortcuts.length + 1,
              separatorBuilder: (_, __) => const SizedBox(width: 8),
              itemBuilder: (_, i) {
                if (i == _shortcuts.length) {
                  return ActionChip(
                    avatar: const Icon(Icons.add_rounded, size: 18),
                    label: const Text('Add'),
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
                      padding: const EdgeInsets.symmetric(horizontal: 16),
                    ),
                    onPressed: () => _launchApp(app),
                    child: Text(app.name),
                  ),
                );
              },
            ),
          ),

          const SizedBox(height: 18),

          // Expressive Top Pills: Power, Voice, Mute, Menu, Source
          Row(
            mainAxisAlignment: MainAxisAlignment.spaceBetween,
            children: [
              _circlePill(
                icon: Icons.power_settings_new_rounded,
                label: 'Power',
                bg: const Color(0xFF4A1B1B),
                fg: const Color(0xFFFFB4AB),
                onTap: () => _sendKey('Power'),
              ),
              _circlePill(
                icon: Icons.mic_rounded,
                label: 'Voice',
                bg: cs.primaryContainer,
                fg: cs.onPrimaryContainer,
                onTap: () => _sendKey('Voice'),
              ),
              _circlePill(
                icon: Icons.volume_off_rounded,
                label: 'Mute',
                bg: cs.surfaceContainerHigh,
                fg: cs.onSurface,
                onTap: () => _sendKey('VolumeMute'),
              ),
              _circlePill(
                icon: Icons.menu_rounded,
                label: 'Menu',
                bg: cs.surfaceContainerHigh,
                fg: cs.onSurface,
                onTap: () => _sendKey('Menu'),
              ),
              _circlePill(
                icon: Icons.input_rounded,
                label: 'Input',
                bg: cs.surfaceContainerHigh,
                fg: cs.onSurface,
                onTap: () => _sendKey('TvInput'),
              ),
            ],
          ),

          const SizedBox(height: 22),

          // Sculpted Main Deck: VOL Rocker | Circular D-Pad | CH Rocker
          Row(
            mainAxisAlignment: MainAxisAlignment.spaceBetween,
            crossAxisAlignment: CrossAxisAlignment.center,
            children: [
              _rocker(
                cs: cs,
                label: 'VOL',
                topIcon: Icons.add_rounded,
                bottomIcon: Icons.remove_rounded,
                onTop: () => _sendKey('VolumeUp'),
                onBottom: () => _sendKey('VolumeDown'),
              ),
              _buildExpressiveDpad(cs),
              _rocker(
                cs: cs,
                label: 'CH',
                topIcon: Icons.keyboard_arrow_up_rounded,
                bottomIcon: Icons.keyboard_arrow_down_rounded,
                onTop: () => _sendKey('ChannelUp'),
                onBottom: () => _sendKey('ChannelDown'),
              ),
            ],
          ),

          const SizedBox(height: 22),

          // Core Navigation + Media Pills
          Row(
            children: [
              Expanded(
                child: FilledButton.tonalIcon(
                  onPressed: () => _sendKey('Back'),
                  icon: const Icon(Icons.arrow_back_rounded, size: 20),
                  label: const Text('Back'),
                ),
              ),
              const SizedBox(width: 8),
              Expanded(
                child: FilledButton.tonalIcon(
                  onPressed: () => _sendKey('Home'),
                  icon: const Icon(Icons.home_rounded, size: 20),
                  label: const Text('Home'),
                ),
              ),
              const SizedBox(width: 8),
              Expanded(
                child: FilledButton(
                  style: FilledButton.styleFrom(
                    backgroundColor: _showNumpad
                        ? cs.primary
                        : cs.secondaryContainer,
                    foregroundColor: _showNumpad
                        ? cs.onPrimary
                        : cs.onSecondaryContainer,
                  ),
                  onPressed: () => setState(() => _showNumpad = !_showNumpad),
                  child: const Text('123'),
                ),
              ),
            ],
          ),

          const SizedBox(height: 12),

          // Sculpted Media Bar
          Container(
            padding: const EdgeInsets.symmetric(vertical: 8, horizontal: 10),
            decoration: BoxDecoration(
              color: cs.surfaceContainer,
              borderRadius: BorderRadius.circular(28),
            ),
            child: Row(
              mainAxisAlignment: MainAxisAlignment.spaceEvenly,
              children: [
                IconButton(
                  onPressed: () => _sendKey('MediaPrev'),
                  icon: const Icon(Icons.skip_previous_rounded),
                ),
                IconButton(
                  onPressed: () => _sendKey('MediaRewind'),
                  icon: const Icon(Icons.fast_rewind_rounded),
                ),
                FilledButton(
                  onPressed: () => _sendKey('MediaPlayPause'),
                  style: FilledButton.styleFrom(
                    shape: const CircleBorder(),
                    padding: const EdgeInsets.all(16),
                  ),
                  child: const Icon(Icons.play_arrow_rounded, size: 28),
                ),
                IconButton(
                  onPressed: () => _sendKey('MediaFastForward'),
                  icon: const Icon(Icons.fast_forward_rounded),
                ),
                IconButton(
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
              padding: const EdgeInsets.only(top: 14),
              child: _buildNumpad(cs),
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
            child: Padding(
              padding: const EdgeInsets.all(14),
              child: Icon(icon, color: fg, size: 22),
            ),
          ),
        ),
        const SizedBox(height: 5),
        Text(
          label,
          style: TextStyle(
            fontSize: 11,
            fontWeight: FontWeight.w500,
            color: Theme.of(context).colorScheme.onSurfaceVariant,
          ),
        ),
      ],
    );
  }

  Widget _rocker({
    required ColorScheme cs,
    required String label,
    required IconData topIcon,
    required IconData bottomIcon,
    required VoidCallback onTop,
    required VoidCallback onBottom,
  }) {
    return Container(
      width: 62,
      padding: const EdgeInsets.symmetric(vertical: 8),
      decoration: BoxDecoration(
        color: cs.surfaceContainerHigh,
        borderRadius: BorderRadius.circular(999),
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          IconButton(onPressed: onTop, icon: Icon(topIcon, size: 28)),
          Padding(
            padding: const EdgeInsets.symmetric(vertical: 6),
            child: Text(
              label,
              style: TextStyle(
                fontSize: 11,
                fontWeight: FontWeight.w700,
                color: cs.onSurfaceVariant,
              ),
            ),
          ),
          IconButton(onPressed: onBottom, icon: Icon(bottomIcon, size: 28)),
        ],
      ),
    );
  }

  Widget _buildExpressiveDpad(ColorScheme cs) {
    return Container(
      width: 204,
      height: 204,
      decoration: BoxDecoration(
        shape: BoxShape.circle,
        color: cs.surfaceContainerHigh,
      ),
      child: Stack(
        alignment: Alignment.center,
        children: [
          Positioned(
            top: 6,
            child: IconButton(
              iconSize: 36,
              onPressed: () => _sendKey('DpadUp'),
              icon: const Icon(Icons.keyboard_arrow_up_rounded),
            ),
          ),
          Positioned(
            bottom: 6,
            child: IconButton(
              iconSize: 36,
              onPressed: () => _sendKey('DpadDown'),
              icon: const Icon(Icons.keyboard_arrow_down_rounded),
            ),
          ),
          Positioned(
            left: 6,
            child: IconButton(
              iconSize: 36,
              onPressed: () => _sendKey('DpadLeft'),
              icon: const Icon(Icons.keyboard_arrow_left_rounded),
            ),
          ),
          Positioned(
            right: 6,
            child: IconButton(
              iconSize: 36,
              onPressed: () => _sendKey('DpadRight'),
              icon: const Icon(Icons.keyboard_arrow_right_rounded),
            ),
          ),
          SizedBox(
            width: 78,
            height: 78,
            child: FilledButton(
              style: FilledButton.styleFrom(shape: const CircleBorder()),
              onPressed: () => _sendKey('DpadCenter'),
              child: const Text(
                'OK',
                style: TextStyle(fontSize: 18, fontWeight: FontWeight.w700),
              ),
            ),
          ),
        ],
      ),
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
        color: cs.surfaceContainer,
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
                            child: FilledButton.tonal(
                              style: FilledButton.styleFrom(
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
                                  fontWeight: FontWeight.w600,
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
