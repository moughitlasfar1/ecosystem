import 'dart:async';
import 'dart:convert';
import 'dart:math' as math;
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import '../core/clipboard_bridge.dart';
import '../core/discovery_service.dart';
import '../core/l10n.dart';
import '../core/pairing_service.dart';
import '../core/protocol.dart';
import '../core/secure_channel.dart';
import '../core/theme_manager.dart';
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

/// Material 3 Expressive 10-foot Android TV UI matching TV.dc.html:
/// - Deep Abyssal Teal (#061F21) canvas with dual radial ambient glows (#009699 & #A63B1F)
/// - Top bar: ECOSYSTEM brand + PC (#B9B9FF) & Phone (#FFB4A0) status pills
/// - Left #0F4B4E 52px hero card with animated M3 Expressive wavy squiggle bar + focus-ringed 72px pills
/// - Right stacked 44px cards: Coral #FFDBD0 phone notifications + Frosted Glass PC/Files tile
/// - Bottom OK · Select / Back · Home remote hint pills
class TvHomeScreen extends StatefulWidget {
  final PlatformBridge platformBridge;
  final VoidCallback onSwitchToMobile;
  final EcosystemL10n l10n;
  final ValueChanged<AppLocale>? onChangeLocale;
  final ThemeManager? themeManager;

  const TvHomeScreen({
    super.key,
    required this.platformBridge,
    required this.onSwitchToMobile,
    this.l10n = const EcosystemL10n(AppLocale.en),
    this.onChangeLocale,
    this.themeManager,
  });

  @override
  State<TvHomeScreen> createState() => _TvHomeScreenState();
}

class _TvHomeScreenState extends State<TvHomeScreen>
    with SingleTickerProviderStateMixin {
  final DiscoveryService _discovery = DiscoveryService();
  final PairingService _pairing = PairingService();
  final EcosystemWsClient _wsClient = EcosystemWsClient();
  final List<FocusNode> _tileNodes = List.generate(4, (_) => FocusNode());

  late final AnimationController _waveController;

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
  bool _phoneActive = false;
  int _focusedIndex = 0;
  int _notificationCount = 0;
  String _lastCastTitle = '';
  Map<String, dynamic>? _remoteMedia;
  List<DiscoveredPeer> _lastDiscoveredPcs = const [];
  _TvNotificationBanner? _activeBanner;
  _TvNotificationBanner? _lastNotification;
  Timer? _bannerTimer;
  StreamSubscription? _incomingSub;
  StreamSubscription? _localPeerSub;
  StreamSubscription? _peersSub;
  StreamSubscription? _connSub;

  @override
  void initState() {
    super.initState();
    _waveController = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 2200),
    )..repeat();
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
    _pinPollTimer = Timer.periodic(
      const Duration(seconds: 1),
      (_) => _refreshLocalServerInfo(),
    );

    _incomingSub = _wsClient.incoming.listen(_onRemoteEvent);
    _localPeerSub = widget.platformBridge.localPeerMessages.listen((msg) {
      if (mounted && !_phoneActive) {
        setState(() => _phoneActive = true);
      }
      _onRemoteEvent(msg);
    });
    _connSub = _wsClient.connectionState.listen((ok) {
      if (!mounted) return;
      setState(() {
        _connected = ok;
        if (!ok) _authenticated = false;
      });
    });

    final saved = await widget.platformBridge.getSavedPeer(role: 'pc');
    if (saved != null && mounted) {
      await _linkToHub(saved);
    }

    _peersSub = _discovery.peersStream.listen((peers) async {
      final pcPeers = peers.where((p) => p.deviceType == 'pc').toList();
      _lastDiscoveredPcs = pcPeers;
      if (pcPeers.isEmpty) return;
      final pcHub = pcPeers.first;
      final trusted = await _pairing.isPeerTrusted(
        pcHub.deviceId,
        fingerprint: pcHub.fingerprint,
      );
      final hasCircleCert =
          await widget.platformBridge.getMyDeviceCertificate(_deviceId) != null;
      if (!trusted && !hasCircleCert) return;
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
        _localPairingRemaining =
            (info['pairingRemainingSecs'] as num?)?.toInt() ?? 0;
        _localPin = (info['pin'] as String?) ?? '';
        _localFingerprint =
            (info['fingerprint'] as String?) ?? _localFingerprint;
      });
    }
  }

  Future<void> _applyTvTrustCirclePayload(Map<String, dynamic> syncMap) async {
    final revokedList = await widget.platformBridge.applyTrustCircleSync(syncMap);
    if (revokedList == null) return;
    final revokedSet = revokedList.toSet();
    for (final revId in revokedSet) {
      await _pairing.revokeTrustedPeer(revId);
      if (_hub?.deviceId == revId) {
        _wsClient.disconnect();
      }
    }
    final certs = (syncMap['certificates'] as List?) ?? const [];
    for (final raw in certs) {
      if (raw is Map) {
        final devId = raw['device_id']?.toString() ?? '';
        final devPub = raw['device_pubkey']?.toString() ?? '';
        if (devId.isNotEmpty &&
            devPub.isNotEmpty &&
            devId != _deviceId &&
            !revokedSet.contains(devId)) {
          await _pairing.saveTrustedPeer(devId, devPub);
          await widget.platformBridge.savePinnedServerKey(devId, devPub);
        }
      }
    }
    await _refreshLocalServerInfo();
    if (!_connected && mounted) {
      if (_lastDiscoveredPcs.isNotEmpty) {
        final pcHub = _lastDiscoveredPcs.first;
        final trusted = await _pairing.isPeerTrusted(
          pcHub.deviceId,
          fingerprint: pcHub.fingerprint,
        );
        final hasCircleCert =
            await widget.platformBridge.getMyDeviceCertificate(_deviceId) != null;
        if (trusted || hasCircleCert) {
          unawaited(_linkToHub(pcHub));
        }
      } else {
        final saved = await widget.platformBridge.getSavedPeer(role: 'pc');
        if (saved != null && mounted) {
          unawaited(_linkToHub(saved));
        }
      }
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
      final name =
          (msg.fields['device_name'] as String?) ?? _hub?.name ?? 'Linux PC';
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
      if (nonceB64 == null ||
          srvEphB64 == null ||
          srvPubB64 == null ||
          srvSigB64 == null) {
        return;
      }
      final srvNonce = base64Decode(nonceB64);
      final srvEph = base64Decode(srvEphB64);
      final srvPub = base64Decode(srvPubB64);
      final srvProto = ProtocolVersion.tryFromJson(msg.fields['proto']);
      final srvCaps = (msg.fields['caps'] as List?)?.cast<String>();
      final srvHelloHash = (srvProto != null && srvCaps != null)
          ? await SecureChannelDart.helloCapsHash(srvProto, srvCaps)
          : null;

      final sigOk = await SecureChannelDart.verifyServerHandshake(
        serverDeviceId: msg.deviceId,
        serverPubKeyB64: srvPubB64,
        serverNonce: srvNonce,
        serverEphemeralPub: srvEph,
        serverSignatureB64: srvSigB64,
        serverHelloHash: srvHelloHash,
      );
      if (!sigOk) {
        _wsClient.disconnect();
        return;
      }

      if (await widget.platformBridge.isCircleRevoked(msg.deviceId)) {
        await _pairing.revokeTrustedPeer(msg.deviceId);
        _wsClient.disconnect();
        return;
      }
      var pinnedKey = await _pairing.getPinnedPeerPublicKey(msg.deviceId);
      final rawCert = msg.fields['device_cert'];
      if (pinnedKey == null && _pendingHubPin == null && rawCert is Map) {
        final certMap = Map<String, dynamic>.from(rawCert);
        final circleOk = await widget.platformBridge.verifyServerCertificate(
          msg.deviceId,
          srvPubB64,
          certMap,
        );
        if (circleOk) {
          await _pairing.saveTrustedPeer(msg.deviceId, srvPubB64);
          await widget.platformBridge.savePinnedServerKey(msg.deviceId, srvPubB64);
          pinnedKey = srvPubB64;
        }
      }
      if (pinnedKey != null && pinnedKey != srvPubB64) {
        _wsClient.disconnect();
        return;
      }
      if (pinnedKey != null) {
        await widget.platformBridge.savePinnedServerKey(msg.deviceId, srvPubB64);
      }

      final cliHelloHash = await SecureChannelDart.helloCapsHash(
        ProtocolVersion.current,
        kDefaultClientCaps,
      );
      final (channel, cliEphB64, cliNonceB64) =
          await SecureChannelDart.establishClientChannel(
        serverDeviceId: msg.deviceId,
        serverEd25519Pub: srvPub,
        serverNonce: srvNonce,
        serverX25519Pub: srvEph,
        serverHelloHash: srvHelloHash,
        clientHelloHash: srvHelloHash != null ? cliHelloHash : null,
      );
      _wsClient.sendPlaintextHandshake(
        EcosystemMessage.keyExchange(
          deviceId: _deviceId,
          ephemeralPubkey: cliEphB64,
          clientNonce: cliNonceB64,
          proto: ProtocolVersion.current,
          caps: kDefaultClientCaps,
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
        final myCert = await widget.platformBridge.getMyDeviceCertificate(_deviceId);
        _wsClient.send(
          EcosystemMessage.authResponse(
            deviceId: _deviceId,
            signature: sig,
            deviceCert: myCert,
          ),
        );
      }
    } else if (msg.type == 'auth_result') {
      final ok = msg.fields['authenticated'] == true;
      if (mounted) {
        setState(() => _authenticated = ok);
        await _refreshLocalServerInfo();
      }
    } else if (msg.type == 'pair_response') {
      final accepted = msg.fields['accepted'] == true;
      final peerKey = msg.fields['public_key'] as String?;
      if (accepted && peerKey != null && msg.deviceId.isNotEmpty) {
        await _pairing.saveTrustedPeer(msg.deviceId, peerKey);
        await widget.platformBridge.savePinnedServerKey(msg.deviceId, peerKey);
        final rawSync = msg.fields['trust_circle_sync'];
        if (rawSync is Map) {
          await _applyTvTrustCirclePayload(Map<String, dynamic>.from(rawSync));
        }
        if (mounted) {
          setState(() => _authenticated = true);
          await _refreshLocalServerInfo();
        }
      }
    } else if (msg.type == 'trust_circle_sync') {
      await _applyTvTrustCirclePayload(Map<String, dynamic>.from(msg.fields));
    } else if (msg.type == 'theme_sync') {
      if (msg.deviceId != _deviceId) {
        final rawSeed = (msg.fields['seed'] as num?)?.toInt();
        final rawMode = msg.fields['mode'] as String?;
        if (rawSeed != null && rawMode != null) {
          await widget.themeManager?.applyRemoteThemeSync(
            seed: rawSeed,
            mode: rawMode,
            useDynamicColor: msg.fields['use_dynamic_color'] as bool?,
            presetId: msg.fields['preset_id'] as String?,
          );
        }
      }
    } else if (msg.type == 'cast_intent') {
      final url = msg.fields['url'] as String?;
      final title = (msg.fields['title'] as String?) ?? 'LAN Media Stream';
      final action = msg.fields['action'] as String?;
      final encToken = msg.fields['encrypted_token'] as String?;
      if (url != null && action == 'play' && mounted) {
        setState(() => _lastCastTitle = title);
        Navigator.of(context).push(
          MaterialPageRoute(
            builder: (_) => MediaReceiverScreen(
              streamUrl: url,
              title: title,
              encryptedToken: encToken,
              pcWsUri: _hub?.wsUri,
              deviceId: _deviceId,
              pairing: _pairing,
            ),
          ),
        );
      }
    } else if (msg.type == 'find_device') {
      final action = (msg.fields['action'] as String?) ?? '';
      final target = (msg.fields['target'] as String?) ?? '';
      if (target == 'tv' || target.isEmpty) {
        if (action == 'ring') {
          final txt = (msg.fields['message'] as String?) ?? 'Ping from PC Hub';
          await widget.platformBridge.startFindDeviceAlarm(message: txt);
        } else if (action == 'stop') {
          await widget.platformBridge.stopFindDeviceAlarm();
        }
      }
    } else if (msg.type == 'media_state') {
      final target = (msg.fields['target'] as String?) ?? '';
      if (target == 'phone' || target == 'pc') {
        if (mounted) {
          setState(() => _remoteMedia = Map<String, dynamic>.from(msg.fields));
        }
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
      final banner = _TvNotificationBanner(
        id: notifId,
        appName: (msg.fields['app_name'] as String?) ?? 'Phone',
        title: (msg.fields['title'] as String?) ?? '',
        body: (msg.fields['body'] as String?) ?? '',
      );
      if (mounted) {
        setState(() {
          _phoneActive = true;
          _notificationCount += 1;
          _activeBanner = banner;
          _lastNotification = banner;
        });
      }
      _bannerTimer = Timer(const Duration(seconds: 6), () {
        if (mounted) setState(() => _activeBanner = null);
      });
    }
  }

  /// Spatial 10-foot D-Pad map:
  ///   Left hero buttons: [0] [1]
  ///   Right stacked cards: [2] (top) / [3] (bottom)
  void _applyVirtualDpad(String key) {
    setState(() {
      if (key == 'DpadRight' || key == 'RightArrow') {
        if (_focusedIndex == 0) {
          _focusedIndex = 1;
        } else if (_focusedIndex == 1) {
          _focusedIndex = 2;
        }
      } else if (key == 'DpadLeft' || key == 'LeftArrow') {
        if (_focusedIndex == 2 || _focusedIndex == 3) {
          _focusedIndex = 1;
        } else if (_focusedIndex == 1) {
          _focusedIndex = 0;
        }
      } else if (key == 'DpadDown' || key == 'DownArrow') {
        if (_focusedIndex == 2) {
          _focusedIndex = 3;
        } else if (_focusedIndex == 0) {
          _focusedIndex = 1;
        }
      } else if (key == 'DpadUp' || key == 'UpArrow') {
        if (_focusedIndex == 3) {
          _focusedIndex = 2;
        } else if (_focusedIndex == 1) {
          _focusedIndex = 0;
        }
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
    if (logical == LogicalKeyboardKey.select ||
        logical == LogicalKeyboardKey.enter) {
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
            const SizedBox(height: 12),
            TextField(
              controller: pinCtrl,
              keyboardType: TextInputType.number,
              maxLength: 6,
              decoration: const InputDecoration(
                labelText: '6-digit PIN shown on PC',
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
    if (index == 0) {
      if (_localPairingOpen) {
        await widget.platformBridge.disableLocalPairing();
      } else {
        await widget.platformBridge.enableLocalPairing();
      }
      await _refreshLocalServerInfo();
      return;
    }
    if (index == 1) {
      await _showManualConnectDialog();
      return;
    }
    if (index == 2) {
      if (_lastNotification != null) {
        setState(() {
          _activeBanner = _lastNotification;
        });
        _bannerTimer?.cancel();
        _bannerTimer = Timer(const Duration(seconds: 6), () {
          if (mounted) setState(() => _activeBanner = null);
        });
      }
      return;
    }
    if (index == 3) {
      widget.onSwitchToMobile();
    }
  }

  String _formatPin(String raw) {
    if (raw.length == 6) {
      return '${raw.substring(0, 3)} ${raw.substring(3)}';
    }
    return raw.isEmpty ? '------' : raw;
  }

  @override
  void dispose() {
    _waveController.dispose();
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
    final waveFraction = _localPairingOpen
        ? (_localPairingRemaining / 120.0).clamp(0.08, 1.0)
        : (_authenticated ? 0.62 : 0.42);

    final heroEyebrow = _localPairingOpen
        ? 'Pairing open · ${_localPairingRemaining}s · SHA-256 ${_localFingerprint.isEmpty ? "..." : _localFingerprint}'
        : (_lastCastTitle.isNotEmpty
            ? 'Last cast · $_lastCastTitle'
            : (_authenticated
                ? 'Encrypted ChaCha20 link active'
                : 'Ready to cast & control'));

    final heroHeadline = _localPairingOpen
        ? 'TV PIN\n${_formatPin(_localPin)}'
        : (_authenticated
            ? 'Linked with\n${_hub?.name ?? "Linux PC"}'
            : 'Ready for\nyour phone');

    return Scaffold(
      backgroundColor: cs.surface,
      body: Stack(
        children: [
          // Dual Ambient Radial Glows driven by active M3 Expressive ColorScheme
          Positioned.fill(
            child: DecoratedBox(
              decoration: BoxDecoration(
                color: cs.surface,
                gradient: RadialGradient(
                  center: const Alignment(-0.76, -0.70),
                  radius: 1.05,
                  colors: [
                    cs.primary.withValues(alpha: 0.36),
                    Colors.transparent,
                  ],
                  stops: const [0.0, 0.65],
                ),
              ),
            ),
          ),
          Positioned.fill(
            child: DecoratedBox(
              decoration: BoxDecoration(
                gradient: RadialGradient(
                  center: const Alignment(1.0, 1.0),
                  radius: 0.95,
                  colors: [
                    cs.tertiary.withValues(alpha: 0.28),
                    Colors.transparent,
                  ],
                  stops: const [0.0, 0.65],
                ),
              ),
            ),
          ),

          // Main 10-foot Focusable Stage
          Focus(
            onKeyEvent: _handleTvKey,
            child: SafeArea(
              child: Padding(
                padding:
                    const EdgeInsets.symmetric(horizontal: 52, vertical: 34),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    // Top Bar: ECOSYSTEM + PC / Phone Live Status Pills
                    Row(
                      mainAxisAlignment: MainAxisAlignment.spaceBetween,
                      children: [
                        Text(
                          'ECOSYSTEM',
                          style: TextStyle(
                            fontSize: 26,
                            fontWeight: FontWeight.w900,
                            letterSpacing: 3.1,
                            color: cs.primary,
                          ),
                        ),
                        Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            for (final loc in AppLocale.values) ...[
                              InkWell(
                                borderRadius: BorderRadius.circular(18),
                                onTap: () => widget.onChangeLocale?.call(loc),
                                child: Container(
                                  height: 44,
                                  padding: const EdgeInsets.symmetric(horizontal: 14),
                                  alignment: Alignment.center,
                                  decoration: BoxDecoration(
                                    color: widget.l10n.locale == loc
                                        ? cs.primary
                                        : cs.onSurface.withValues(alpha: 0.10),
                                    borderRadius: BorderRadius.circular(18),
                                  ),
                                  child: Text(
                                    EcosystemL10n(loc).code.toUpperCase(),
                                    style: TextStyle(
                                      fontSize: 15,
                                      fontWeight: FontWeight.w800,
                                      color: widget.l10n.locale == loc
                                          ? cs.onPrimary
                                          : cs.onSurface,
                                    ),
                                  ),
                                ),
                              ),
                              const SizedBox(width: 8),
                            ],
                            const SizedBox(width: 6),
                            _statusPill(
                              cs: cs,
                              label: widget.l10n.t('tab.pc'),
                              dotColor: _authenticated
                                  ? cs.secondary
                                  : cs.secondary.withValues(alpha: 0.35),
                            ),
                            const SizedBox(width: 14),
                            _statusPill(
                              cs: cs,
                              label: 'Phone',
                              dotColor: _phoneActive || _localPairingOpen
                                  ? cs.tertiary
                                  : cs.tertiary.withValues(alpha: 0.45),
                            ),
                          ],
                        ),
                      ],
                    ),

                    const SizedBox(height: 24),

                    // Main 2-Column Expressive Bento
                    Expanded(
                      child: Row(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          // Left Hero Card (52px radius)
                          Expanded(
                            flex: 15,
                            child: Container(
                              padding:
                                  const EdgeInsets.fromLTRB(42, 36, 42, 36),
                              decoration: BoxDecoration(
                                color: cs.primaryContainer,
                                borderRadius: BorderRadius.circular(52),
                              ),
                              child: Column(
                                crossAxisAlignment: CrossAxisAlignment.start,
                                children: [
                                  Text(
                                    heroEyebrow,
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style: TextStyle(
                                      fontSize: 20,
                                      fontWeight: FontWeight.w800,
                                      color: cs.primary,
                                    ),
                                  ),
                                  const SizedBox(height: 12),
                                  Text(
                                    heroHeadline,
                                    maxLines: 2,
                                    overflow: TextOverflow.ellipsis,
                                    style: TextStyle(
                                      fontSize: 52,
                                      height: 1.04,
                                      fontWeight: FontWeight.w900,
                                      letterSpacing: -1.5,
                                      color: cs.onPrimaryContainer,
                                    ),
                                  ),
                                  const SizedBox(height: 20),

                                  // M3 Expressive Animated Wavy Squiggle Progress Bar
                                  SizedBox(
                                    height: 26,
                                    width: double.infinity,
                                    child: AnimatedBuilder(
                                      animation: _waveController,
                                      builder: (_, __) => CustomPaint(
                                        painter: _WavySquigglePainter(
                                          progress: waveFraction,
                                          phase: _waveController.value *
                                              2 *
                                              math.pi,
                                          waveColor: cs.primary,
                                          trackColor: cs.onPrimaryContainer
                                              .withValues(alpha: 0.25),
                                        ),
                                      ),
                                    ),
                                  ),

                                  if (_remoteMedia != null &&
                                      ((_remoteMedia!['status'] == 'playing') ||
                                          (_remoteMedia!['status'] == 'paused')) &&
                                      ((_remoteMedia!['title'] as String?) ?? '')
                                          .isNotEmpty) ...[
                                    const SizedBox(height: 16),
                                    Container(
                                      padding: const EdgeInsets.symmetric(
                                          horizontal: 18, vertical: 12),
                                      decoration: BoxDecoration(
                                        color: cs.surface.withValues(alpha: 0.72),
                                        borderRadius: BorderRadius.circular(24),
                                      ),
                                      child: Row(
                                        mainAxisSize: MainAxisSize.min,
                                        children: [
                                          Icon(
                                            _remoteMedia!['status'] == 'playing'
                                                ? Icons.music_note_rounded
                                                : Icons.pause_circle_outline_rounded,
                                            size: 22,
                                            color: cs.primary,
                                          ),
                                          const SizedBox(width: 10),
                                          Expanded(
                                            child: Text(
                                              '${(_remoteMedia!['target'] == 'phone') ? 'Phone' : 'PC'} · '
                                              '${_remoteMedia!['title']}'
                                              '${((_remoteMedia!['player'] as String?) ?? '').isNotEmpty ? ' · ${_remoteMedia!['player']}' : ''}',
                                              maxLines: 1,
                                              overflow: TextOverflow.ellipsis,
                                              style: TextStyle(
                                                fontSize: 18,
                                                fontWeight: FontWeight.w800,
                                                color: cs.onSurface,
                                              ),
                                            ),
                                          ),
                                        ],
                                      ),
                                    ),
                                  ],

                                  const Spacer(),

                                  // Focusable 72px Expressive Pill Actions
                                  Row(
                                    children: [
                                      _tvFocusButton(
                                        cs: cs,
                                        index: 0,
                                        label: _localPairingOpen
                                            ? widget.l10n.t('tv.close_pairing')
                                            : widget.l10n.t('tv.pair_device'),
                                        background: cs.primary,
                                        foreground: cs.onPrimary,
                                      ),
                                      const SizedBox(width: 16),
                                      _tvFocusButton(
                                        cs: cs,
                                        index: 1,
                                        label: _authenticated
                                            ? widget.l10n.t('tv.pc_linked')
                                            : widget.l10n.t('tv.pair_pc'),
                                        background: cs.surfaceContainerHigh,
                                        foreground: cs.onSurface,
                                      ),
                                    ],
                                  ),
                                ],
                              ),
                            ),
                          ),

                          const SizedBox(width: 24),

                          // Right Stacked 44px Cards
                          Expanded(
                            flex: 10,
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.stretch,
                              children: [
                                Expanded(
                                  child: _tvSideCard(
                                    index: 2,
                                    background: cs.tertiaryContainer,
                                    eyebrow: widget.l10n.t('tv.from_phone'),
                                    eyebrowColor: cs.onTertiaryContainer
                                        .withValues(alpha: 0.8),
                                    title: _notificationCount == 0
                                        ? widget.l10n.t('tv.no_notifs')
                                        : (_notificationCount == 1
                                            ? '1 notification'
                                            : '$_notificationCount notifications'),
                                    titleColor: cs.onTertiaryContainer,
                                    ringColor: cs.onSurface,
                                  ),
                                ),
                                const SizedBox(height: 24),
                                Expanded(
                                  child: _tvSideCard(
                                    index: 3,
                                    background: cs.surfaceContainerHigh,
                                    eyebrow: widget.l10n.t('tv.from_pc'),
                                    eyebrowColor: cs.onSurfaceVariant,
                                    title: widget.l10n.t('tv.files_touch'),
                                    titleColor: cs.onSurface,
                                    ringColor: cs.primary,
                                  ),
                                ),
                              ],
                            ),
                          ),
                        ],
                      ),
                    ),

                    const SizedBox(height: 22),

                    // Bottom Remote Hint Pills
                    Row(
                      children: [
                        _hintPill(cs, 'OK · Select'),
                        const SizedBox(width: 14),
                        _hintPill(cs, 'Back · Home'),
                      ],
                    ),
                  ],
                ),
              ),
            ),
          ),

          // Expressive Floating Notification Banner
          if (_activeBanner != null)
            Positioned(
              top: 28,
              right: 40,
              child: Container(
                width: 440,
                padding: const EdgeInsets.all(22),
                decoration: BoxDecoration(
                  color: cs.tertiaryContainer,
                  borderRadius: BorderRadius.circular(32),
                  boxShadow: [
                    BoxShadow(
                      color: Colors.black.withValues(alpha: 0.45),
                      blurRadius: 28,
                      offset: const Offset(0, 12),
                    ),
                  ],
                ),
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    CircleAvatar(
                      radius: 22,
                      backgroundColor: cs.tertiary,
                      child: Text(
                        _activeBanner!.appName.isNotEmpty
                            ? _activeBanner!.appName[0].toUpperCase()
                            : 'N',
                        style: TextStyle(
                          fontWeight: FontWeight.w900,
                          color: cs.onTertiary,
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
                              fontWeight: FontWeight.w800,
                              color: cs.tertiary,
                            ),
                          ),
                          const SizedBox(height: 2),
                          Text(
                            _activeBanner!.title,
                            style: TextStyle(
                              fontSize: 19,
                              fontWeight: FontWeight.w900,
                              color: cs.onTertiaryContainer,
                            ),
                          ),
                          if (_activeBanner!.body.isNotEmpty) ...[
                            const SizedBox(height: 3),
                            Text(
                              _activeBanner!.body,
                              maxLines: 2,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                fontSize: 15,
                                fontWeight: FontWeight.w600,
                                color: cs.onTertiaryContainer
                                    .withValues(alpha: 0.8),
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

  Widget _statusPill({
    required ColorScheme cs,
    required String label,
    required Color dotColor,
  }) {
    return Container(
      height: 48,
      padding: const EdgeInsets.symmetric(horizontal: 22),
      decoration: BoxDecoration(
        color: cs.onSurface.withValues(alpha: 0.10),
        borderRadius: BorderRadius.circular(28),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Container(
            width: 12,
            height: 12,
            decoration: BoxDecoration(
              color: dotColor,
              shape: BoxShape.circle,
            ),
          ),
          const SizedBox(width: 10),
          Text(
            label,
            style: TextStyle(
              fontSize: 21,
              fontWeight: FontWeight.w700,
              color: cs.onSurface,
            ),
          ),
        ],
      ),
    );
  }

  Widget _hintPill(ColorScheme cs, String text) {
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 18, vertical: 8),
      decoration: BoxDecoration(
        color: cs.onSurface.withValues(alpha: 0.10),
        borderRadius: BorderRadius.circular(20),
      ),
      child: Text(
        text,
        style: TextStyle(
          fontSize: 18,
          fontWeight: FontWeight.w700,
          color: cs.onSurfaceVariant,
        ),
      ),
    );
  }

  Widget _tvFocusButton({
    required ColorScheme cs,
    required int index,
    required String label,
    required Color background,
    required Color foreground,
  }) {
    final isFocused = _focusedIndex == index;
    return Focus(
      focusNode: _tileNodes[index],
      onFocusChange: (hasFocus) {
        if (hasFocus) setState(() => _focusedIndex = index);
      },
      child: AnimatedScale(
        duration: const Duration(milliseconds: 180),
        curve: Curves.easeOutBack,
        scale: isFocused ? 1.04 : 1.0,
        child: AnimatedContainer(
          duration: const Duration(milliseconds: 180),
          padding: const EdgeInsets.all(4),
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(44),
            border: Border.all(
              color: isFocused ? cs.onSurface : Colors.transparent,
              width: 5,
            ),
          ),
          child: Material(
            color: background,
            borderRadius: BorderRadius.circular(40),
            child: InkWell(
              borderRadius: BorderRadius.circular(40),
              onTap: () => _activateTile(index),
              child: SizedBox(
                height: 68,
                child: Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 36),
                  child: Center(
                    child: Text(
                      label,
                      style: TextStyle(
                        fontSize: 23,
                        fontWeight: FontWeight.w800,
                        color: foreground,
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _tvSideCard({
    required int index,
    required Color background,
    required String eyebrow,
    required Color eyebrowColor,
    required String title,
    required Color titleColor,
    required Color ringColor,
  }) {
    final isFocused = _focusedIndex == index;
    return Focus(
      focusNode: _tileNodes[index],
      onFocusChange: (hasFocus) {
        if (hasFocus) setState(() => _focusedIndex = index);
      },
      child: AnimatedScale(
        duration: const Duration(milliseconds: 180),
        curve: Curves.easeOutBack,
        scale: isFocused ? 1.03 : 1.0,
        child: AnimatedContainer(
          duration: const Duration(milliseconds: 180),
          padding: const EdgeInsets.all(4),
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(48),
            border: Border.all(
              color: isFocused ? ringColor : Colors.transparent,
              width: 5,
            ),
          ),
          child: Material(
            color: background,
            borderRadius: BorderRadius.circular(44),
            child: InkWell(
              borderRadius: BorderRadius.circular(44),
              onTap: () => _activateTile(index),
              child: Padding(
                padding: const EdgeInsets.symmetric(
                  horizontal: 34,
                  vertical: 24,
                ),
                child: Column(
                  mainAxisAlignment: MainAxisAlignment.center,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      eyebrow,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        fontSize: 20,
                        fontWeight: FontWeight.w700,
                        color: eyebrowColor,
                      ),
                    ),
                    const SizedBox(height: 6),
                    Text(
                      title,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        fontSize: 34,
                        fontWeight: FontWeight.w900,
                        letterSpacing: -0.6,
                        color: titleColor,
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// Material 3 Expressive animated wavy squiggle bar.
class _WavySquigglePainter extends CustomPainter {
  final double progress;
  final double phase;
  final Color waveColor;
  final Color trackColor;

  const _WavySquigglePainter({
    required this.progress,
    required this.phase,
    required this.waveColor,
    required this.trackColor,
  });

  @override
  void paint(Canvas canvas, Size size) {
    final midY = size.height / 2;
    final splitX = (size.width * progress).clamp(24.0, size.width - 12.0);

    final wavePaint = Paint()
      ..color = waveColor
      ..strokeWidth = 5.5
      ..style = PaintingStyle.stroke
      ..strokeCap = StrokeCap.round;

    final trackPaint = Paint()
      ..color = trackColor
      ..strokeWidth = 5.5
      ..style = PaintingStyle.stroke
      ..strokeCap = StrokeCap.round;

    final wavePath = Path();
    const wavelength = 48.0;
    const amplitude = 6.0;
    for (double x = 4; x <= splitX; x += 2.0) {
      final y = midY + math.sin((x / wavelength) * 2 * math.pi - phase) * amplitude;
      if (x == 4) {
        wavePath.moveTo(x, y);
      } else {
        wavePath.lineTo(x, y);
      }
    }
    canvas.drawPath(wavePath, wavePaint);

    if (splitX + 12 < size.width - 4) {
      canvas.drawLine(
        Offset(splitX + 12, midY),
        Offset(size.width - 4, midY),
        trackPaint,
      );
    }
  }

  @override
  bool shouldRepaint(covariant _WavySquigglePainter old) =>
      old.progress != progress ||
      old.phase != phase ||
      old.waveColor != waveColor ||
      old.trackColor != trackColor;
}
