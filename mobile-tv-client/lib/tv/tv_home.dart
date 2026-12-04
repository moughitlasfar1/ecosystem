import 'dart:async';
import 'dart:convert';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import '../core/clipboard_bridge.dart';
import '../core/discovery_service.dart';
import '../core/pairing_service.dart';
import '../core/protocol.dart';
import '../core/secure_channel.dart';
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
  String _publicKey = '';
  String _privateSeed = '';
  bool _localPairingOpen = false;
  int _localPairingRemaining = 0;
  String _localPin = '';
  String _localFingerprint = '';
  String? _pendingHubPin;
  Timer? _pinPollTimer;
  DiscoveredPeer? _hub;
  bool _connected = false;
  bool _authenticated = false;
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
    _publicKey = await _pairing.getOrCreatePublicKeyBase64();
    _privateSeed = await _pairing.getOrCreatePrivateSeedBase64();
    await widget.platformBridge.startClipboardService(
      deviceId: _deviceId,
      privateSeedB64: _privateSeed,
    );
    await _refreshLocalServerInfo();
    _pinPollTimer = Timer.periodic(const Duration(seconds: 2), (_) => _refreshLocalServerInfo());

    // Receive events BOTH from PC Hub AND directly from Phone via LocalPeerServer (PC OFF!)
    _incomingSub = _wsClient.incoming.listen(_onRemoteEvent);
    _localPeerSub = widget.platformBridge.localPeerMessages.listen(_onRemoteEvent);
    _connSub = _wsClient.connectionState.listen((ok) {
      if (!mounted) return;
      setState(() {
        _connected = ok;
        if (!ok) _authenticated = false;
        _statusSubtitle = ok
            ? 'Linked to ${_hub?.name ?? "PC Hub"} • TV PIN: $_localPin'
            : 'Direct Peer Ready (:8900) • TV PIN: $_localPin';
      });
    });

    final saved = await widget.platformBridge.getSavedPeer(role: 'pc');
    if (saved != null && mounted) {
      await _linkToHub(saved);
    }

    _peersSub = _discovery.peersStream.listen((peers) async {
      final pcPeers = peers.where((p) => p.deviceType == 'pc').toList();
      if (pcPeers.isEmpty) return;
      final pcHub = pcPeers.first;
      final trusted = await _pairing.isPeerTrusted(
        pcHub.deviceId,
        fingerprint: pcHub.fingerprint,
      );
      if (!trusted) return;
      final ipChanged = _hub == null ||
          _hub!.host != pcHub.host ||
          _hub!.port != pcHub.port;
      if (!_connected || ipChanged) {
        _linkToHub(pcHub);
      }
    });

    await _discovery.start();
  }

  Future<void> _refreshLocalServerInfo() async {
    final info = await widget.platformBridge.getLocalServerInfo();
    if (info != null && mounted) {
      setState(() {
        _localPairingOpen = info['pairingOpen'] == true;
        _localPairingRemaining = (info['pairingRemainingSecs'] as num?)?.toInt() ?? 0;
        _localPin = (info['pin'] as String?) ?? '';
        _localFingerprint = (info['fingerprint'] as String?) ?? _localFingerprint;
        final pinText = _localPairingOpen
            ? 'TV Pairing Open (${_localPairingRemaining}s) • PIN: $_localPin'
            : 'Encrypted Direct Peer (:8900) • Pairing Closed';
        _statusSubtitle = _authenticated
            ? 'Authenticated with ${_hub?.name ?? "PC Hub"} • $pinText'
            : pinText;
      });
    }
  }

  Future<void> _linkToHub(DiscoveredPeer peer, {String? pin}) async {
    if (pin != null && pin.length == 6) {
      _pendingHubPin = pin;
    }
    if (mounted) {
      setState(() {
        _hub = peer;
        _authenticated = false;
        _statusSubtitle = 'Authenticating with ${peer.name}...';
      });
    }
    _wsClient.connect(peer.wsUri);
    await widget.platformBridge.configureBackgroundLink(
      peer: peer,
      deviceId: _deviceId,
      privateSeedB64: _privateSeed,
    );
  }

  Future<void> _onRemoteEvent(EcosystemMessage msg) async {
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
        });
      }
    } else if (msg.type == 'auth_challenge') {
      final nonceB64 = msg.fields['nonce'] as String?;
      final srvEphB64 = msg.fields['ephemeral_pubkey'] as String?;
      final srvPubB64 = msg.fields['server_pubkey'] as String?;
      final srvSigB64 = msg.fields['server_signature'] as String?;
      if (nonceB64 == null || srvEphB64 == null || srvPubB64 == null || srvSigB64 == null) {
        return;
      }
      final srvNonce = base64Decode(nonceB64);
      final srvEph = base64Decode(srvEphB64);
      final srvPub = base64Decode(srvPubB64);

      final sigOk = await SecureChannelDart.verifyServerHandshake(
        serverDeviceId: msg.deviceId,
        serverPubKeyB64: srvPubB64,
        serverNonce: srvNonce,
        serverEphemeralPub: srvEph,
        serverSignatureB64: srvSigB64,
      );
      if (!sigOk) {
        _wsClient.disconnect();
        return;
      }

      final pinnedKey = await _pairing.getPinnedPeerPublicKey(msg.deviceId);
      if (pinnedKey != null && pinnedKey != srvPubB64) {
        _wsClient.disconnect();
        return;
      }

      final (channel, cliEphB64, cliNonceB64) = await SecureChannelDart.establishClientChannel(
        serverDeviceId: msg.deviceId,
        serverEd25519Pub: srvPub,
        serverNonce: srvNonce,
        serverX25519Pub: srvEph,
      );
      _wsClient.sendPlaintextHandshake(
        EcosystemMessage.keyExchange(
          deviceId: _deviceId,
          ephemeralPubkey: cliEphB64,
          clientNonce: cliNonceB64,
        ),
      );
      _wsClient.attachSecureChannel(channel);

      final sig = await _pairing.signBytesBase64(channel.channelBinding);
      final pin = _pendingHubPin;
      if (pin != null && pin.length == 6) {
        _pendingHubPin = null;
        _wsClient.send(
          EcosystemMessage.pairRequest(
            deviceId: _deviceId,
            pin: pin,
            deviceName: 'Android TV',
            deviceType: 'tv',
            publicKey: _publicKey,
            signature: sig,
          ),
        );
      } else {
        _wsClient.send(
          EcosystemMessage.authResponse(
            deviceId: _deviceId,
            signature: sig,
          ),
        );
      }
    } else if (msg.type == 'auth_result') {
      final ok = msg.fields['authenticated'] == true;
      if (mounted) {
        setState(() {
          _authenticated = ok;
        });
        await _refreshLocalServerInfo();
      }
    } else if (msg.type == 'pair_response') {
      final accepted = msg.fields['accepted'] == true;
      final peerKey = msg.fields['public_key'] as String?;
      if (accepted && peerKey != null && msg.deviceId.isNotEmpty) {
        await _pairing.saveTrustedPeer(msg.deviceId, peerKey);
        await widget.platformBridge.savePinnedServerKey(msg.deviceId, peerKey);
        if (mounted) {
          setState(() => _authenticated = true);
          await _refreshLocalServerInfo();
        }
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
    final pinCtrl = TextEditingController();
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Pair & Link PC Hub'),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            TextField(
              controller: hostCtrl,
              decoration: const InputDecoration(labelText: 'PC LAN IP'),
            ),
            const SizedBox(height: 10),
            TextField(
              controller: pinCtrl,
              keyboardType: TextInputType.number,
              maxLength: 6,
              decoration: const InputDecoration(
                labelText: '6-digit PIN shown on PC (first time)',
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
            child: const Text('Link'),
          ),
        ],
      ),
    );
    if (confirmed != true) return;
    final host = hostCtrl.text.trim();
    final pin = pinCtrl.text.trim();
    if (host.isEmpty) return;
    await _linkToHub(
      DiscoveredPeer(
        deviceId: '$host:8900',
        name: 'PC ($host)',
        deviceType: 'pc',
        host: host,
        port: 8900,
        fingerprint: 'manual',
      ),
      pin: pin.length == 6 ? pin : null,
    );
  }

  Future<void> _activateTile(int index) async {
    if (index == 1) {
      if (_localPairingOpen) {
        await widget.platformBridge.disableLocalPairing();
      } else {
        await widget.platformBridge.enableLocalPairing();
      }
      await _refreshLocalServerInfo();
      return;
    }
    if (index == 2) {
      await _showManualConnectDialog();
      return;
    }
    if (index == 3) {
      widget.onSwitchToMobile();
    }
  }

  @override
  void dispose() {
    _pinPollTimer?.cancel();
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
      (
        _localPairingOpen ? 'TV PIN: $_localPin (${_localPairingRemaining}s)' : 'Open TV Pairing (2 min)',
        _localPairingOpen ? Icons.lock_open_rounded : Icons.lock_rounded,
        _localPairingOpen
            ? 'SHA-256: $_localFingerprint • Select to close'
            : 'Pairing closed by default • Select to open for 2 min'
      ),
      (
        _authenticated ? 'PC Hub Authenticated' : 'Pair PC Hub',
        _authenticated ? Icons.verified_user_rounded : Icons.lan_rounded,
        _hub != null ? _hub!.name : 'Select to pair with PC'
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
