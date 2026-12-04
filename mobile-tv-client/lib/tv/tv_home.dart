import 'dart:async';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import '../core/clipboard_bridge.dart';
import '../core/discovery_service.dart';
import '../core/pairing_service.dart';
import '../core/protocol.dart';
import '../core/ws_client.dart';
import 'media_receiver_screen.dart';

class _TvNotificationBanner {
  final String id;
  final String appName;
  final String title;
  final String body;

  const _TvNotificationBanner({
    required this.id,
    required this.appName,
    required this.title,
    required this.body,
  });
}

/// Google TV / Material 3 Expressive 10-foot UI following Tesler's Law:
/// - Zero setup clutter: auto-discovers and links to Ecosystem PC Hub automatically
/// - Large expressive squircle tiles (`28px`) with smooth focus scaling (`1.04x`)
/// - Floating M3 Expressive Notification Banner with app monogram badge
class TvHomeScreen extends StatefulWidget {
  final PlatformBridge platformBridge;
  final VoidCallback onSwitchToMobile;

  const TvHomeScreen({
    super.key,
    required this.platformBridge,
    required this.onSwitchToMobile,
  });

  @override
  State<TvHomeScreen> createState() => _TvHomeScreenState();
}

class _TvHomeScreenState extends State<TvHomeScreen> {
  final DiscoveryService _discovery = DiscoveryService();
  final PairingService _pairing = PairingService();
  final EcosystemWsClient _wsClient = EcosystemWsClient();
  final List<FocusNode> _tileNodes = List.generate(4, (_) => FocusNode());

  String _deviceId = 'tv-init';
  DiscoveredPeer? _hub;
  bool _connected = false;
  int _focusedIndex = 0;
  String _statusSubtitle = 'Direct Peer Ready (:8900) • Works with Phone or PC';
  _TvNotificationBanner? _activeBanner;
  Timer? _bannerTimer;
  StreamSubscription? _incomingSub;
  StreamSubscription? _localPeerSub;
  StreamSubscription? _peersSub;
  StreamSubscription? _connSub;

  @override
  void initState() {
    super.initState();
    _bootstrap();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _tileNodes[0].requestFocus();
    });
  }

  Future<void> _bootstrap() async {
    _deviceId = await _pairing.getOrCreateDeviceId('tv');
    await widget.platformBridge.startClipboardService();

    // Receive events BOTH from PC Hub AND directly from Phone via LocalPeerServer (PC OFF!)
    _incomingSub = _wsClient.incoming.listen(_onRemoteEvent);
    _localPeerSub = widget.platformBridge.localPeerMessages.listen(_onRemoteEvent);
    _connSub = _wsClient.connectionState.listen((ok) {
      if (!mounted) return;
      setState(() {
        _connected = ok;
        _statusSubtitle = ok
            ? 'Linked to ${_hub?.name ?? "PC Hub"} + Direct Phone Ready'
            : 'Direct Peer Ready (:8900) • Phone works even with PC off';
      });
    });

    final saved = await widget.platformBridge.getSavedPeer(role: 'pc');
    if (saved != null && mounted) {
      await _linkToHub(saved);
    }

    _peersSub = _discovery.peersStream.listen((peers) {
      final pcPeers = peers.where((p) => p.deviceType == 'pc').toList();
      if (pcPeers.isEmpty) return;
      final pcHub = pcPeers.first;
      final ipChanged = _hub == null ||
          _hub!.host != pcHub.host ||
          _hub!.port != pcHub.port;
      if (!_connected || ipChanged) {
        _linkToHub(pcHub);
      }
    });

    await _discovery.start();
  }

  Future<void> _linkToHub(DiscoveredPeer peer) async {
    if (mounted) {
      setState(() {
        _hub = peer;
        _statusSubtitle = 'Linking to ${peer.name}...';
      });
    }
    _wsClient.connect(peer.wsUri);
    await widget.platformBridge.configureBackgroundLink(
      peer: peer,
      deviceId: _deviceId,
    );
  }

  void _onRemoteEvent(EcosystemMessage msg) {
    if (msg.type == 'discovery_beacon') {
      final name = (msg.fields['device_name'] as String?) ?? _hub?.name ?? 'PC Hub';
      final host = _hub?.host ?? (msg.fields['ip'] as String?) ?? '';
      final port = _hub?.port ?? (msg.fields['port'] as num?)?.toInt() ?? 8900;
      if (mounted && host.isNotEmpty) {
        setState(() {
          _hub = DiscoveredPeer(
            deviceId: msg.deviceId,
            name: name,
            deviceType: (msg.fields['device_type'] as String?) ?? 'pc',
            host: host,
            port: port,
            fingerprint: (msg.fields['fingerprint'] as String?) ?? '',
          );
          _statusSubtitle = 'Connected to $name • Ready for Cast & Alerts';
        });
      }
    } else if (msg.type == 'cast_intent') {
      final url = msg.fields['url'] as String?;
      final title = (msg.fields['title'] as String?) ?? 'LAN Media Stream';
      final action = msg.fields['action'] as String?;
      if (url != null && action == 'play' && mounted) {
        Navigator.of(context).push(
          MaterialPageRoute(
            builder: (_) => MediaReceiverScreen(streamUrl: url, title: title),
          ),
        );
      }
    } else if (msg.type == 'key_action') {
      final key = msg.fields['key'] as String? ?? '';
      _applyVirtualDpad(key);
    } else if (msg.type == 'notification_mirror') {
      final notifId = (msg.fields['notification_id'] as String?) ?? '';
      final dismissed = msg.fields['dismissed'] == true;
      if (dismissed) {
        if (_activeBanner?.id == notifId && mounted) {
          setState(() => _activeBanner = null);
        }
        return;
      }
      _bannerTimer?.cancel();
      if (mounted) {
        setState(() {
          _activeBanner = _TvNotificationBanner(
            id: notifId,
            appName: (msg.fields['app_name'] as String?) ?? 'Phone',
            title: (msg.fields['title'] as String?) ?? '',
            body: (msg.fields['body'] as String?) ?? '',
          );
        });
      }
      _bannerTimer = Timer(const Duration(seconds: 6), () {
        if (mounted) setState(() => _activeBanner = null);
      });
    }
  }

  void _applyVirtualDpad(String key) {
    setState(() {
      if (key == 'DpadRight' || key == 'RightArrow') {
        _focusedIndex = (_focusedIndex + 1) % _tileNodes.length;
      } else if (key == 'DpadLeft' || key == 'LeftArrow') {
        _focusedIndex = (_focusedIndex - 1 + _tileNodes.length) % _tileNodes.length;
      } else if (key == 'DpadDown' || key == 'DownArrow') {
        _focusedIndex = (_focusedIndex + 2) % _tileNodes.length;
      } else if (key == 'DpadUp' || key == 'UpArrow') {
        _focusedIndex = (_focusedIndex - 2 + _tileNodes.length) % _tileNodes.length;
      } else if (key == 'DpadCenter' || key == 'Return') {
        _activateTile(_focusedIndex);
      }
    });
    _tileNodes[_focusedIndex].requestFocus();
  }

  KeyEventResult _handleTvKey(FocusNode node, KeyEvent event) {
    if (event is! KeyDownEvent) return KeyEventResult.ignored;

    final logical = event.logicalKey;
    if (logical == LogicalKeyboardKey.arrowRight) {
      _applyVirtualDpad('DpadRight');
      return KeyEventResult.handled;
    }
    if (logical == LogicalKeyboardKey.arrowLeft) {
      _applyVirtualDpad('DpadLeft');
      return KeyEventResult.handled;
    }
    if (logical == LogicalKeyboardKey.arrowDown) {
      _applyVirtualDpad('DpadDown');
      return KeyEventResult.handled;
    }
    if (logical == LogicalKeyboardKey.arrowUp) {
      _applyVirtualDpad('DpadUp');
      return KeyEventResult.handled;
    }
    if (logical == LogicalKeyboardKey.select || logical == LogicalKeyboardKey.enter) {
      _activateTile(_focusedIndex);
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  Future<void> _showManualConnectDialog() async {
    final hostCtrl = TextEditingController(text: _hub?.host ?? '192.168.1.6');
    final host = await showDialog<String>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Link PC Hub'),
        content: TextField(
          controller: hostCtrl,
          decoration: const InputDecoration(labelText: 'PC LAN IP'),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(ctx, hostCtrl.text.trim()),
            child: const Text('Link'),
          ),
        ],
      ),
    );
    if (host == null || host.isEmpty) return;
    await _linkToHub(
      DiscoveredPeer(
        deviceId: '$host:8900',
        name: 'PC ($host)',
        deviceType: 'pc',
        host: host,
        port: 8900,
        fingerprint: 'manual',
      ),
    );
  }

  void _activateTile(int index) {
    if (index == 2) {
      _showManualConnectDialog();
      return;
    }
    if (index == 3) {
      widget.onSwitchToMobile();
    }
  }

  @override
  void dispose() {
    _bannerTimer?.cancel();
    _incomingSub?.cancel();
    _localPeerSub?.cancel();
    _peersSub?.cancel();
    _connSub?.cancel();
    for (final node in _tileNodes) {
      node.dispose();
    }
    _discovery.dispose();
    _wsClient.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final tiles = [
      ('Cast Ready', Icons.cast_connected_rounded, 'Stream movies directly over Wi-Fi'),
      ('Remote Ready', Icons.settings_remote_rounded, 'Controlled from Pixel & PC'),
      (
        _connected ? 'Hub Linked' : 'Link PC Hub',
        _connected ? Icons.check_circle_rounded : Icons.lan_rounded,
        _hub != null ? _hub!.name : 'Automatic discovery active'
      ),
      ('Controller Mode', Icons.touch_app_rounded, 'Switch to touch & remote UI'),
    ];

    return Scaffold(
      backgroundColor: cs.surface,
      body: Stack(
        children: [
          Focus(
            onKeyEvent: _handleTvKey,
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 48, vertical: 38),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Row(
                    mainAxisAlignment: MainAxisAlignment.spaceBetween,
                    children: [
                      Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          const Text(
                            'Ecosystem TV',
                            style: TextStyle(
                              fontSize: 38,
                              fontWeight: FontWeight.w700,
                              letterSpacing: -0.6,
                            ),
                          ),
                          const SizedBox(height: 6),
                          Text(
                            _statusSubtitle,
                            style: TextStyle(
                              fontSize: 18,
                              color: cs.onSurfaceVariant,
                            ),
                          ),
                        ],
                      ),
                      Container(
                        padding: const EdgeInsets.symmetric(
                          horizontal: 20,
                          vertical: 10,
                        ),
                        decoration: BoxDecoration(
                          color: cs.tertiaryContainer,
                          borderRadius: BorderRadius.circular(999),
                        ),
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            Container(
                              width: 10,
                              height: 10,
                              decoration: BoxDecoration(
                                shape: BoxShape.circle,
                                color: cs.tertiary,
                              ),
                            ),
                            const SizedBox(width: 10),
                            Text(
                              _connected ? 'PC • Direct Ready' : 'Direct Peer Ready',
                              style: TextStyle(
                                fontSize: 17,
                                fontWeight: FontWeight.w700,
                                color: cs.onTertiaryContainer,
                              ),
                            ),
                          ],
                        ),
                      ),
                    ],
                  ),
                  const SizedBox(height: 36),
                  Expanded(
                    child: GridView.builder(
                      gridDelegate: const SliverGridDelegateWithFixedCrossAxisCount(
                        crossAxisCount: 2,
                        mainAxisSpacing: 26,
                        crossAxisSpacing: 26,
                        childAspectRatio: 2.2,
                      ),
                      itemCount: tiles.length,
                      itemBuilder: (_, index) {
                        final (title, icon, subtitle) = tiles[index];
                        final isFocused = _focusedIndex == index;
                        return Focus(
                          focusNode: _tileNodes[index],
                          onFocusChange: (hasFocus) {
                            if (hasFocus) setState(() => _focusedIndex = index);
                          },
                          child: AnimatedScale(
                            duration: const Duration(milliseconds: 170),
                            curve: Curves.easeOutCubic,
                            scale: isFocused ? 1.04 : 1.0,
                            child: Material(
                              color: isFocused
                                  ? cs.primaryContainer
                                  : cs.surfaceContainer,
                              borderRadius: BorderRadius.circular(32),
                              child: InkWell(
                                onTap: () => _activateTile(index),
                                borderRadius: BorderRadius.circular(32),
                                child: Padding(
                                  padding: const EdgeInsets.all(28),
                                  child: Row(
                                    children: [
                                      CircleAvatar(
                                        radius: 32,
                                        backgroundColor: isFocused
                                            ? cs.primary
                                            : cs.surfaceContainerHigh,
                                        child: Icon(
                                          icon,
                                          size: 32,
                                          color: isFocused
                                              ? cs.onPrimary
                                              : cs.primary,
                                        ),
                                      ),
                                      const SizedBox(width: 22),
                                      Expanded(
                                        child: Column(
                                          mainAxisAlignment:
                                              MainAxisAlignment.center,
                                          crossAxisAlignment:
                                              CrossAxisAlignment.start,
                                          children: [
                                            Text(
                                              title,
                                              style: TextStyle(
                                                fontSize: 24,
                                                fontWeight: FontWeight.w700,
                                                color: isFocused
                                                    ? cs.onPrimaryContainer
                                                    : cs.onSurface,
                                              ),
                                            ),
                                            const SizedBox(height: 6),
                                            Text(
                                              subtitle,
                                              style: TextStyle(
                                                fontSize: 16,
                                                color: isFocused
                                                    ? cs.onPrimaryContainer
                                                        .withValues(alpha: 0.8)
                                                    : cs.onSurfaceVariant,
                                              ),
                                            ),
                                          ],
                                        ),
                                      ),
                                    ],
                                  ),
                                ),
                              ),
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
          if (_activeBanner != null)
            Positioned(
              top: 28,
              right: 36,
              child: Container(
                width: 440,
                padding: const EdgeInsets.all(20),
                decoration: BoxDecoration(
                  color: cs.surfaceContainerHigh.withValues(alpha: 0.96),
                  borderRadius: BorderRadius.circular(28),
                  boxShadow: const [
                    BoxShadow(
                      color: Colors.black54,
                      blurRadius: 28,
                      offset: Offset(0, 12),
                    ),
                  ],
                ),
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    CircleAvatar(
                      radius: 22,
                      backgroundColor: cs.primaryContainer,
                      child: Text(
                        _activeBanner!.appName.isNotEmpty
                            ? _activeBanner!.appName[0].toUpperCase()
                            : 'N',
                        style: TextStyle(
                          fontWeight: FontWeight.w700,
                          color: cs.onPrimaryContainer,
                        ),
                      ),
                    ),
                    const SizedBox(width: 14),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          Text(
                            _activeBanner!.appName,
                            style: TextStyle(
                              fontSize: 14,
                              fontWeight: FontWeight.w700,
                              color: cs.primary,
                            ),
                          ),
                          const SizedBox(height: 3),
                          Text(
                            _activeBanner!.title,
                            style: const TextStyle(
                              fontSize: 18,
                              fontWeight: FontWeight.w700,
                            ),
                          ),
                          if (_activeBanner!.body.isNotEmpty) ...[
                            const SizedBox(height: 4),
                            Text(
                              _activeBanner!.body,
                              maxLines: 2,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                fontSize: 15,
                                color: cs.onSurfaceVariant,
                              ),
                            ),
                          ],
                        ],
                      ),
                    ),
                  ],
                ),
              ),
            ),
        ],
      ),
    );
  }
}
