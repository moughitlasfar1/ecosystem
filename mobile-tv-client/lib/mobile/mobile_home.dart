import 'dart:async';
import 'dart:convert';
import 'package:flutter/material.dart';
import '../core/clipboard_bridge.dart';
import '../core/discovery_service.dart';
import '../core/pairing_service.dart';
import '../core/protocol.dart';
import '../core/secure_channel.dart';
import '../core/ws_client.dart';
import 'files_screen.dart';
import 'remote_screen.dart';
import 'touchpad_screen.dart';

/// Pixel Material 3 Expressive decentralized multi-peer mobile shell:
/// - Connects simultaneously and independently to PC (`_pcWs`) AND Android TV (`_tvWs`)
/// - Zero PC requirement: when only Phone + TV are powered on, TV Remote, File Share,
///   and Notification Mirroring work directly Phone <-> TV over LAN!
/// - Tesler's Law: automatic discovery, automatic routing, 3 focused tabs (`Trackpad`, `TV Remote`, `Files`)
class MobileHomeScreen extends StatefulWidget {
  final PlatformBridge platformBridge;
  final VoidCallback onSwitchToTv;

  const MobileHomeScreen({
    super.key,
    required this.platformBridge,
    required this.onSwitchToTv,
  });

  @override
  State<MobileHomeScreen> createState() => _MobileHomeScreenState();
}

class _MobileHomeScreenState extends State<MobileHomeScreen>
    with WidgetsBindingObserver {
  final DiscoveryService _discovery = DiscoveryService();
  final PairingService _pairing = PairingService();
  final EcosystemWsClient _pcWs = EcosystemWsClient();
  final EcosystemWsClient _tvWs = EcosystemWsClient();

  String _deviceId = 'phone-init';
  String _publicKey = '';
  String _privateSeed = '';
  int _tabIndex = 0; // 0 = Trackpad, 1 = TV Remote, 2 = Files
  List<DiscoveredPeer> _peers = [];
  Set<String> _trustedIds = {};
  Set<String> _trustedFingerprints = {};

  DiscoveredPeer? _pcPeer;
  DiscoveredPeer? _tvPeer;
  bool _pcConnected = false;
  bool _tvConnected = false;
  bool _pcAuthenticated = false;
  bool _tvAuthenticated = false;
  String? _pcSessionToken;
  String? _tvSessionToken;
  String? _pendingPcPin;
  String? _pendingTvPin;
  bool _notifAccessEnabled = false;

  StreamSubscription? _peersSub;
  StreamSubscription? _pcConnSub;
  StreamSubscription? _tvConnSub;
  StreamSubscription? _pcInSub;
  StreamSubscription? _tvInSub;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _bootstrap();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed) {
      _refreshPermissionsAndReconnect();
    }
  }

  Future<void> _refreshPermissionsAndReconnect() async {
    final enabled = await widget.platformBridge.isNotificationAccessEnabled();
    if (mounted) setState(() => _notifAccessEnabled = enabled);
    if (_pcPeer != null && !_pcWs.isConnected) _pcWs.connect(_pcPeer!.wsUri);
    if (_tvPeer != null && !_tvWs.isConnected) _tvWs.connect(_tvPeer!.wsUri);
  }

  bool _isPeerRecognized(DiscoveredPeer peer) {
    if (_trustedIds.contains(peer.deviceId)) return true;
    if (peer.fingerprint.isNotEmpty &&
        peer.fingerprint != 'manual' &&
        peer.fingerprint != 'saved' &&
        _trustedFingerprints.contains(peer.fingerprint)) {
      return true;
    }
    return false;
  }

  Future<void> _reloadTrustCache() async {
    final ids = await _pairing.listTrustedDeviceIds();
    final fps = await _pairing.listTrustedFingerprints();
    if (mounted) {
      setState(() {
        _trustedIds = ids;
        _trustedFingerprints = fps;
      });
    }
  }

  Future<void> _bootstrap() async {
    _deviceId = await _pairing.getOrCreateDeviceId('phone');
    _publicKey = await _pairing.getOrCreatePublicKeyBase64();
    _privateSeed = await _pairing.getOrCreatePrivateSeedBase64();
    await _reloadTrustCache();
    await widget.platformBridge.startClipboardService(
      deviceId: _deviceId,
      privateSeedB64: _privateSeed,
    );
    _notifAccessEnabled = await widget.platformBridge.isNotificationAccessEnabled();

    _peersSub = _discovery.peersStream.listen(_onPeersDiscovered);

    _pcConnSub = _pcWs.connectionState.listen((ok) {
      if (mounted) {
        setState(() {
          _pcConnected = ok;
          if (!ok) {
            _pcAuthenticated = false;
            _pcSessionToken = null;
          }
        });
      }
    });
    _tvConnSub = _tvWs.connectionState.listen((ok) {
      if (mounted) {
        setState(() {
          _tvConnected = ok;
          if (!ok) {
            _tvAuthenticated = false;
            _tvSessionToken = null;
          }
        });
      }
    });

    _pcInSub = _pcWs.incoming.listen((m) => _handleIncoming(m, isTv: false));
    _tvInSub = _tvWs.incoming.listen((m) => _handleIncoming(m, isTv: true));

    // Independently auto-reconnect to BOTH saved PC and saved TV (authenticated via Ed25519 challenge)
    final savedPc = await widget.platformBridge.getSavedPeer(role: 'pc');
    if (savedPc != null && mounted) {
      await _connectPeer(savedPc);
    }

    final savedTv = await widget.platformBridge.getSavedPeer(role: 'tv');
    if (savedTv != null && mounted) {
      await _connectPeer(savedTv);
    }

    if (mounted) setState(() {});
    await _discovery.start();
  }

  Future<void> _onPeersDiscovered(List<DiscoveredPeer> list) async {
    if (!mounted) return;
    setState(() => _peers = list);

    for (final peer in list) {
      final recognized = _isPeerRecognized(peer);
      if (!recognized) continue;
      if (peer.deviceType == 'tv') {
        final ipChanged = _tvPeer == null ||
            _tvPeer!.host != peer.host ||
            _tvPeer!.port != peer.port;
        if (!_tvConnected || ipChanged) {
          await _connectPeer(peer);
        }
      } else {
        final ipChanged = _pcPeer == null ||
            _pcPeer!.host != peer.host ||
            _pcPeer!.port != peer.port;
        if (!_pcConnected || ipChanged) {
          await _connectPeer(peer);
        }
      }
    }
  }

  void _showAuthBanner(String message) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(content: Text(message), behavior: SnackBarBehavior.floating),
    );
  }

  Future<void> _handleIncoming(EcosystemMessage msg, {required bool isTv}) async {
    final ws = isTv ? _tvWs : _pcWs;

    if (msg.type == 'discovery_beacon') {
      final stableId = msg.deviceId;
      final devType = (msg.fields['device_type'] as String?) ?? (isTv ? 'tv' : 'pc');
      final existing = devType == 'tv' ? _tvPeer : _pcPeer;
      final name = (msg.fields['device_name'] as String?) ??
          existing?.name ??
          (devType == 'tv' ? 'Android TV' : 'PC Hub');
      final fp = (msg.fields['fingerprint'] as String?) ?? '';
      final host = existing?.host ?? (msg.fields['ip'] as String?) ?? '127.0.0.1';
      final port = existing?.port ?? (msg.fields['port'] as num?)?.toInt() ?? 8900;

      final upgraded = DiscoveredPeer(
        deviceId: stableId,
        name: name,
        deviceType: devType,
        host: host,
        port: port,
        fingerprint: fp,
      );

      if (mounted) {
        setState(() {
          if (devType == 'tv') {
            _tvPeer = upgraded;
          } else {
            _pcPeer = upgraded;
          }
        });
      }

      await widget.platformBridge.configureBackgroundLink(
        peer: upgraded,
        deviceId: _deviceId,
        privateSeedB64: _privateSeed,
        role: devType == 'tv' ? 'tv' : 'pc',
      );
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
      final srvFp = await SecureChannelDart.sha256Fingerprint(srvPub);

      // 1) Mutual auth: verify server Ed25519 signature over handshake transcript
      final sigOk = await SecureChannelDart.verifyServerHandshake(
        serverDeviceId: msg.deviceId,
        serverPubKeyB64: srvPubB64,
        serverNonce: srvNonce,
        serverEphemeralPub: srvEph,
        serverSignatureB64: srvSigB64,
      );
      if (!sigOk) {
        ws.disconnect();
        _showAuthBanner('Security alert: server signature verification failed');
        return;
      }

      // 2) Pin verification: check stored key (reconnect) OR expected QR fingerprint (first pair)
      final pendingPin = isTv ? _pendingTvPin : _pendingPcPin;
      final pinnedKey = await _pairing.getPinnedPeerPublicKey(msg.deviceId);
      final expectedPeer = isTv ? _tvPeer : _pcPeer;
      if (pinnedKey != null && pinnedKey != srvPubB64) {
        ws.disconnect();
        _showAuthBanner('Security alert: server identity key changed!');
        return;
      }
      if (pinnedKey == null &&
          expectedPeer != null &&
          expectedPeer.fingerprint.length == 16 &&
          expectedPeer.fingerprint != srvFp) {
        ws.disconnect();
        _showAuthBanner('Security alert: QR fingerprint mismatch ($srvFp)');
        return;
      }

      // 3) Establish ephemeral X25519 + HKDF-SHA256 + ChaCha20-Poly1305 AEAD channel
      final (channel, cliEphB64, cliNonceB64) = await SecureChannelDart.establishClientChannel(
        serverDeviceId: msg.deviceId,
        serverEd25519Pub: srvPub,
        serverNonce: srvNonce,
        serverX25519Pub: srvEph,
      );
      ws.sendPlaintextHandshake(
        EcosystemMessage.keyExchange(
          deviceId: _deviceId,
          ephemeralPubkey: cliEphB64,
          clientNonce: cliNonceB64,
        ),
      );
      ws.attachSecureChannel(channel);

      // 4) Sign 32-byte channel_binding inside the encrypted AEAD channel
      final signature = await _pairing.signBytesBase64(channel.channelBinding);
      if (pendingPin != null && pendingPin.length == 6) {
        if (isTv) {
          _pendingTvPin = null;
        } else {
          _pendingPcPin = null;
        }
        ws.send(
          EcosystemMessage.pairRequest(
            deviceId: _deviceId,
            pin: pendingPin,
            deviceName: 'Pixel Phone',
            deviceType: 'phone',
            publicKey: _publicKey,
            signature: signature,
          ),
        );
      } else {
        ws.send(
          EcosystemMessage.authResponse(
            deviceId: _deviceId,
            signature: signature,
          ),
        );
      }
    } else if (msg.type == 'auth_result') {
      final ok = msg.fields['authenticated'] == true;
      final token = msg.fields['session_token'] as String?;
      if (mounted) {
        setState(() {
          if (isTv) {
            _tvAuthenticated = ok;
            _tvSessionToken = ok ? token : null;
          } else {
            _pcAuthenticated = ok;
            _pcSessionToken = ok ? token : null;
          }
        });
      }
    } else if (msg.type == 'pair_response') {
      final accepted = msg.fields['accepted'] == true;
      final peerKey = msg.fields['public_key'] as String?;
      final token = msg.fields['session_token'] as String?;
      final reason = msg.fields['reason'] as String?;
      final stablePeerId = msg.deviceId;
      if (accepted && peerKey != null && stablePeerId.isNotEmpty) {
        await _pairing.saveTrustedPeer(stablePeerId, peerKey);
        await widget.platformBridge.savePinnedServerKey(stablePeerId, peerKey);
        await _reloadTrustCache();
        if (mounted) {
          setState(() {
            if (isTv) {
              _tvAuthenticated = true;
              _tvSessionToken = token;
            } else {
              _pcAuthenticated = true;
              _pcSessionToken = token;
            }
          });
        }
        _showAuthBanner('Paired & encrypted link active');
      } else if (!accepted && reason != null && reason.isNotEmpty) {
        _showAuthBanner('Pairing failed: $reason');
      }
    }
  }

  Future<void> _connectPeer(
    DiscoveredPeer peer, {
    String? pin,
    bool autoSendIdentity = false,
  }) async {
    final isTv = peer.deviceType == 'tv';
    final ws = isTv ? _tvWs : _pcWs;

    if (pin != null && pin.length == 6) {
      if (isTv) {
        _pendingTvPin = pin;
      } else {
        _pendingPcPin = pin;
      }
    }

    if (mounted) {
      setState(() {
        if (isTv) {
          _tvPeer = peer;
          _tvAuthenticated = false;
          _tvSessionToken = null;
        } else {
          _pcPeer = peer;
          _pcAuthenticated = false;
          _pcSessionToken = null;
        }
      });
    }

    ws.connect(peer.wsUri);
    await widget.platformBridge.configureBackgroundLink(
      peer: peer,
      deviceId: _deviceId,
      privateSeedB64: _privateSeed,
      role: isTv ? 'tv' : 'pc',
    );
  }

  Future<void> _connectAndPair(DiscoveredPeer peer) async {
    final alreadyTrusted = await _pairing.isPeerTrusted(
      peer.deviceId,
      fingerprint: peer.fingerprint,
    );
    if (alreadyTrusted) {
      await _connectPeer(peer);
      return;
    }

    if (!mounted) return;
    final pinController = TextEditingController();
    final pin = await showDialog<String>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text('Pair with ${peer.name}'),
        content: TextField(
          controller: pinController,
          keyboardType: TextInputType.number,
          maxLength: 6,
          decoration: InputDecoration(
            labelText: peer.deviceType == 'tv'
                ? '6-digit PIN shown on TV'
                : '6-digit PIN shown on PC',
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(ctx, pinController.text.trim()),
            child: const Text('Pair'),
          ),
        ],
      ),
    );
    if (pin == null || pin.length != 6) return;
    await _connectPeer(peer, pin: pin);
  }

  Future<void> _showManualConnectDialog() async {
    final uriController = TextEditingController();
    final hostController = TextEditingController();
    final portController = TextEditingController(text: '8900');
    final pinController = TextEditingController();
    String selectedType = 'pc';

    final confirmed = await showDialog<bool>(
      context: context,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setModalState) => AlertDialog(
          title: const Text('Connect Manually'),
          content: SingleChildScrollView(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                SegmentedButton<String>(
                  segments: const [
                    ButtonSegment(value: 'pc', label: Text('PC'), icon: Icon(Icons.computer)),
                    ButtonSegment(value: 'tv', label: Text('Android TV'), icon: Icon(Icons.tv)),
                  ],
                  selected: {selectedType},
                  onSelectionChanged: (s) => setModalState(() => selectedType = s.first),
                ),
                const SizedBox(height: 12),
                TextField(
                  controller: uriController,
                  decoration: const InputDecoration(
                    labelText: 'Pair Link (optional)',
                  ),
                ),
                const SizedBox(height: 10),
                TextField(
                  controller: hostController,
                  decoration: InputDecoration(
                    labelText: '${selectedType == "tv" ? "TV" : "PC"} LAN IP',
                    hintText: selectedType == 'tv' ? '192.168.1.245' : '192.168.1.6',
                  ),
                ),
                const SizedBox(height: 10),
                Row(
                  children: [
                    Expanded(
                      child: TextField(
                        controller: portController,
                        keyboardType: TextInputType.number,
                        decoration: const InputDecoration(labelText: 'Port'),
                      ),
                    ),
                    const SizedBox(width: 8),
                    Expanded(
                      child: TextField(
                        controller: pinController,
                        keyboardType: TextInputType.number,
                        maxLength: 6,
                        decoration: const InputDecoration(labelText: 'PIN (optional)'),
                      ),
                    ),
                  ],
                ),
              ],
            ),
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
      ),
    );

    if (confirmed != true) return;

    final parsedQr = PairingQrPayload.tryParse(uriController.text);
    if (parsedQr != null) {
      await _connectPeer(parsedQr.peer, pin: parsedQr.pin);
      return;
    }

    final host = hostController.text.trim();
    final port = int.tryParse(portController.text.trim()) ?? 8900;
    final pin = pinController.text.trim();
    if (host.isEmpty) return;

    final peer = DiscoveredPeer(
      deviceId: '$host:$port',
      name: selectedType == 'tv' ? 'Android TV ($host)' : 'PC ($host)',
      deviceType: selectedType,
      host: host,
      port: port,
      fingerprint: 'manual',
    );
    await _connectPeer(
      peer,
      pin: pin.length == 6 ? pin : null,
      autoSendIdentity: pin.length != 6,
    );
  }

  void _openEcosystemSheet() {
    final cs = Theme.of(context).colorScheme;
    showModalBottomSheet(
      context: context,
      showDragHandle: true,
      isScrollControlled: true,
      builder: (ctx) => SafeArea(
        child: Padding(
          padding: const EdgeInsets.fromLTRB(20, 4, 20, 24),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Row(
                mainAxisAlignment: MainAxisAlignment.spaceBetween,
                children: [
                  const Text(
                    'Ecosystem Mesh',
                    style: TextStyle(fontSize: 22, fontWeight: FontWeight.w700),
                  ),
                  FilledButton.tonalIcon(
                    onPressed: () {
                      Navigator.pop(ctx);
                      _showManualConnectDialog();
                    },
                    icon: const Icon(Icons.add_link_rounded, size: 18),
                    label: const Text('Manual IP'),
                  ),
                ],
              ),
              const SizedBox(height: 6),
              Text(
                'Any powered-on device links directly — no PC required.',
                style: TextStyle(fontSize: 13, color: cs.onSurfaceVariant),
              ),
              const SizedBox(height: 16),
              _peerTile(
                ctx: ctx,
                cs: cs,
                icon: Icons.computer_rounded,
                title: _pcPeer?.name ?? 'PC Desktop',
                subtitle: _pcConnected
                    ? 'Direct link active (${_pcPeer?.host})'
                    : (_pcPeer != null ? 'Offline / standby' : 'Not linked yet'),
                connected: _pcConnected,
                onTap: _pcPeer != null
                    ? () {
                        Navigator.pop(ctx);
                        _connectPeer(_pcPeer!, autoSendIdentity: true);
                      }
                    : null,
              ),
              const SizedBox(height: 8),
              _peerTile(
                ctx: ctx,
                cs: cs,
                icon: Icons.tv_rounded,
                title: _tvPeer?.name ?? 'Android TV',
                subtitle: _tvConnected
                    ? 'Direct P2P link active (${_tvPeer?.host})'
                    : (_tvPeer != null ? 'Offline / standby' : 'Waiting for TV on Wi-Fi'),
                connected: _tvConnected,
                onTap: _tvPeer != null
                    ? () {
                        Navigator.pop(ctx);
                        _connectPeer(_tvPeer!, autoSendIdentity: true);
                      }
                    : null,
              ),
              if (_peers.isNotEmpty) ...[
                const SizedBox(height: 14),
                Text(
                  'Discovered on Wi-Fi',
                  style: TextStyle(
                    fontSize: 13,
                    fontWeight: FontWeight.w600,
                    color: cs.onSurfaceVariant,
                  ),
                ),
                const SizedBox(height: 8),
                ..._peers.map((peer) => Padding(
                      padding: const EdgeInsets.only(bottom: 6),
                      child: ListTile(
                        tileColor: cs.surfaceContainer,
                        shape: RoundedRectangleBorder(
                          borderRadius: BorderRadius.circular(18),
                        ),
                        leading: Icon(
                          peer.deviceType == 'tv' ? Icons.tv : Icons.computer,
                          color: cs.primary,
                        ),
                        title: Text(peer.name),
                        subtitle: Text('${peer.host}:${peer.port}'),
                        trailing: const Icon(Icons.chevron_right),
                        onTap: () async {
                          Navigator.pop(ctx);
                          await _connectAndPair(peer);
                        },
                      ),
                    )),
              ],
              const SizedBox(height: 12),
              Wrap(
                spacing: 8,
                runSpacing: 8,
                children: [
                  ActionChip(
                    avatar: Icon(
                      _notifAccessEnabled
                          ? Icons.notifications_active
                          : Icons.notifications_none,
                      size: 18,
                    ),
                    label: Text(
                      _notifAccessEnabled
                          ? 'Notifications On'
                          : 'Enable Notifications',
                    ),
                    onPressed: () {
                      Navigator.pop(ctx);
                      widget.platformBridge.openNotificationListenerSettings();
                    },
                  ),
                  ActionChip(
                    avatar: const Icon(Icons.bolt, size: 18),
                    label: const Text('Keep Alive 24/7'),
                    onPressed: () {
                      Navigator.pop(ctx);
                      widget.platformBridge.requestIgnoreBatteryOptimizations();
                    },
                  ),
                  ActionChip(
                    avatar: const Icon(Icons.tv, size: 18),
                    label: const Text('TV Receiver Mode'),
                    onPressed: () {
                      Navigator.pop(ctx);
                      widget.onSwitchToTv();
                    },
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _peerTile({
    required BuildContext ctx,
    required ColorScheme cs,
    required IconData icon,
    required String title,
    required String subtitle,
    required bool connected,
    VoidCallback? onTap,
  }) {
    return Material(
      color: connected ? cs.tertiaryContainer : cs.surfaceContainer,
      borderRadius: BorderRadius.circular(20),
      child: ListTile(
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(20)),
        leading: Icon(icon, color: connected ? cs.tertiary : cs.onSurfaceVariant),
        title: Text(title, style: const TextStyle(fontWeight: FontWeight.w600)),
        subtitle: Text(subtitle),
        trailing: connected
            ? Icon(Icons.check_circle_rounded, color: cs.tertiary)
            : Icon(Icons.radio_button_unchecked, color: cs.onSurfaceVariant),
        onTap: onTap,
      ),
    );
  }

  String _pillLabel() {
    if (_pcAuthenticated && _tvAuthenticated) return 'PC • TV';
    if (_tvAuthenticated) return 'TV Direct';
    if (_pcAuthenticated) return 'PC Linked';
    if (_pcConnected || _tvConnected) return 'Pair Needed';
    return 'Connect';
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _peersSub?.cancel();
    _pcConnSub?.cancel();
    _tvConnSub?.cancel();
    _pcInSub?.cancel();
    _tvInSub?.cancel();
    _discovery.dispose();
    _pcWs.dispose();
    _tvWs.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final anyConnected = _pcAuthenticated || _tvAuthenticated;

    // Smart P2P routing: TV Remote prefers authenticated direct TV socket, falls back to PC relay
    final tvRemoteSocket = _tvAuthenticated ? _tvWs : _pcWs;

    final pages = [
      TouchpadScreen(deviceId: _deviceId, wsClient: _pcWs),
      RemoteScreen(deviceId: _deviceId, wsClient: tvRemoteSocket),
      FilesScreen(
        platformBridge: widget.platformBridge,
        pcPeer: _pcAuthenticated ? _pcPeer : null,
        tvPeer: _tvAuthenticated ? _tvPeer : null,
        pcSessionToken: _pcSessionToken,
        tvSessionToken: _tvSessionToken,
      ),
    ];

    return Scaffold(
      appBar: AppBar(
        title: const Text('Ecosystem'),
        actions: [
          Padding(
            padding: const EdgeInsets.only(right: 14),
            child: InkWell(
              onTap: _openEcosystemSheet,
              borderRadius: BorderRadius.circular(999),
              child: AnimatedContainer(
                duration: const Duration(milliseconds: 220),
                padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 8),
                decoration: BoxDecoration(
                  color: anyConnected
                      ? cs.tertiaryContainer
                      : cs.surfaceContainerHigh,
                  borderRadius: BorderRadius.circular(999),
                ),
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Container(
                      width: 8,
                      height: 8,
                      decoration: BoxDecoration(
                        shape: BoxShape.circle,
                        color: anyConnected
                            ? cs.tertiary
                            : const Color(0xFFFBBF24),
                      ),
                    ),
                    const SizedBox(width: 8),
                    Text(
                      _pillLabel(),
                      style: TextStyle(
                        fontSize: 13,
                        fontWeight: FontWeight.w600,
                        color: anyConnected
                            ? cs.onTertiaryContainer
                            : cs.onSurface,
                      ),
                    ),
                    const SizedBox(width: 4),
                    Icon(
                      Icons.expand_more,
                      size: 16,
                      color: anyConnected
                          ? cs.onTertiaryContainer
                          : cs.onSurfaceVariant,
                    ),
                  ],
                ),
              ),
            ),
          ),
        ],
      ),
      body: AnimatedSwitcher(
        duration: const Duration(milliseconds: 200),
        switchInCurve: Curves.easeOutCubic,
        child: KeyedSubtree(
          key: ValueKey(_tabIndex),
          child: pages[_tabIndex],
        ),
      ),
      bottomNavigationBar: NavigationBar(
        selectedIndex: _tabIndex,
        onDestinationSelected: (idx) => setState(() => _tabIndex = idx),
        destinations: const [
          NavigationDestination(
            icon: Icon(Icons.touch_app_outlined),
            selectedIcon: Icon(Icons.touch_app),
            label: 'Trackpad',
          ),
          NavigationDestination(
            icon: Icon(Icons.settings_remote_outlined),
            selectedIcon: Icon(Icons.settings_remote),
            label: 'TV Remote',
          ),
          NavigationDestination(
            icon: Icon(Icons.folder_shared_outlined),
            selectedIcon: Icon(Icons.folder_shared),
            label: 'Files',
          ),
        ],
      ),
    );
  }
}
