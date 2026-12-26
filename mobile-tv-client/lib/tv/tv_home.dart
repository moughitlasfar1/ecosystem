import 'dart:async';
import 'dart:convert';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:shared_preferences/shared_preferences.dart';
import '../core/clipboard_bridge.dart';
import '../core/connection_grace.dart';
import '../core/discovery_service.dart';
import '../core/l10n.dart';
import '../core/pairing_service.dart';
import '../core/protocol.dart';
import '../core/secure_channel.dart';
import '../core/theme_manager.dart';
import '../core/ui_tokens.dart';
import '../core/ws_client.dart';
import '../mobile/widgets/setup_checklist_card.dart';
import 'image_slideshow_screen.dart';
import 'media_receiver_screen.dart';

/// Minimal 10-foot Android Smart TV UI:
/// - Connection status badge (green connected / pulsing amber discovering)
/// - Large Now Playing title & artist
/// - 4 D-pad focusable buttons: Prev, Play/Pause, Next, Mute (Duration.zero focus switches)
/// - Wide volume bar with unobstructed percentage label
/// - Pairing PIN / SHA-256 overlay shown ONLY when unpaired/untrusted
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
    with WidgetsBindingObserver {
  static const _tvSetupDismissedKey = 'ecosystem_tv_setup_dismissed_v1';
  final DiscoveryService _discovery = DiscoveryService();
  final PairingService _pairing = PairingService();
  final EcosystemWsClient _wsClient = EcosystemWsClient();
  // 0 = Prev, 1 = Play/Pause, 2 = Next, 3 = Mute
  final List<FocusNode> _controlNodes = List.generate(4, (_) => FocusNode());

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
  int _focusedIndex = 1; // Default focus on Play/Pause
  String _lastCastTitle = '';
  Map<String, dynamic>? _remoteMedia;
  double _volume = 0.5;
  bool _muted = false;
  bool _autoEnabledUnpairedPairing = false;
  bool _tvNotifAccessEnabled = false;
  bool _tvAccessibilityEnabled = false;
  bool _setupDismissed = false;
  bool _forceShowSetup = false;
  late final ConnectionGraceTracker _linkGrace = ConnectionGraceTracker(
    onChanged: (_) {
      if (mounted) setState(() {});
    },
  );
  StreamSubscription? _incomingSub;
  StreamSubscription? _localPeerSub;
  StreamSubscription? _peersSub;
  StreamSubscription? _connSub;
  StreamSubscription? _pairHubSub;
  ImageSlideshowController? _imageSlideshowController;
  bool _imageSlideshowOpen = false;
  int _imageSlideRev = 0;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _bootstrap();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _controlNodes[_focusedIndex].requestFocus();
    });
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed) {
      unawaited(_refreshTvPermissions());
      if (!_connected) {
        if (_hub != null) {
          _wsClient.forceReconnect();
        } else {
          unawaited(() async {
            final saved = await widget.platformBridge.getSavedPeer(role: 'pc');
            if (saved != null && mounted && !_connected) {
              await _linkToHub(saved);
            }
          }());
        }
      }
    }
  }

  Future<void> _handlePairHubIntent(Map<String, dynamic> payload) async {
    final host = (payload['host'] as String?)?.trim() ?? '';
    final port = (payload['port'] as num?)?.toInt() ?? 8900;
    final pin = (payload['pin'] as String?)?.trim();
    if (host.isEmpty || port < 1 || port > 65535 || !mounted) return;
    await _linkToHub(
      DiscoveredPeer(
        deviceId: '$host:$port',
        name: 'PC ($host)',
        deviceType: 'pc',
        host: host,
        port: port,
        fingerprint: 'adb-pair',
      ),
      pin: (pin != null && pin.length == 6) ? pin : null,
    );
  }

  Future<void> _refreshTvPermissions() async {
    final notif = await widget.platformBridge.isNotificationAccessEnabled();
    final acc = await widget.platformBridge.isAccessibilityEnabled();
    if (!mounted) return;
    setState(() {
      _tvNotifAccessEnabled = notif;
      _tvAccessibilityEnabled = acc;
    });
  }

  Future<void> _dismissTvSetup() async {
    if (mounted) {
      setState(() {
        _setupDismissed = true;
        _forceShowSetup = false;
      });
    }
    try {
      final prefs = await SharedPreferences.getInstance();
      await prefs.setBool(_tvSetupDismissedKey, true);
    } catch (_) {}
    if (mounted) _controlNodes[_focusedIndex].requestFocus();
  }

  Future<void> _bootstrap() async {
    _deviceId = await _pairing.getOrCreateDeviceId('tv');
    _publicKey = await _pairing.getOrCreatePublicKeyBase64();
    _privateSeed = await _pairing.getOrCreatePrivateSeedBase64();
    await widget.platformBridge.startClipboardService(
      deviceId: _deviceId,
      privateSeedB64: _privateSeed,
    );
    await _refreshTvPermissions();
    try {
      final prefs = await SharedPreferences.getInstance();
      if (mounted) {
        setState(() {
          _setupDismissed = prefs.getBool(_tvSetupDismissedKey) ?? false;
        });
      }
    } catch (_) {}
    await _refreshLocalServerInfo();
    _pinPollTimer = Timer.periodic(
      const Duration(seconds: 2),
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
    _pairHubSub = widget.platformBridge.pairHubStream.listen(_handlePairHubIntent);

    final pendingPair = await widget.platformBridge.consumePendingPairHub();
    if (pendingPair != null && mounted) {
      await _handlePairHubIntent(pendingPair);
    } else {
      final saved = await widget.platformBridge.getSavedPeer(role: 'pc');
      if (saved != null && mounted) {
        await _linkToHub(saved);
      } else if (!_autoEnabledUnpairedPairing) {
        _autoEnabledUnpairedPairing = true;
        await widget.platformBridge.enableLocalPairing();
        await _refreshLocalServerInfo();
      }
    }

    _peersSub = _discovery.peersStream.listen((peers) async {
      final pcPeers = peers.where((p) => p.deviceType == 'pc').toList();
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
        if (mounted) {
          setState(() {
            _authenticated = false;
            _connected = false;
            _hub = null;
          });
        }
      }
    }
  }

  Future<void> _linkToHub(DiscoveredPeer peer, {String? pin}) async {
    setState(() {
      _hub = peer;
      _pendingHubPin = pin;
    });
    _wsClient.connect(peer.wsUri);
  }

  Future<void> _onRemoteEvent(EcosystemMessage msg) async {
    if (msg.type == 'discovery_beacon') {
      final existing = _hub;
      if (existing != null) {
        setState(() {
          _hub = DiscoveredPeer(
            deviceId: msg.deviceId,
            name: (msg.fields['device_name'] as String?) ?? existing.name,
            deviceType: 'pc',
            host: existing.host,
            port: existing.port,
            fingerprint:
                (msg.fields['fingerprint'] as String?) ?? existing.fingerprint,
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
      final srvFp = await SecureChannelDart.sha256Fingerprint(srvPub);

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
      if (mounted && _hub != null) {
        setState(() {
          _hub = DiscoveredPeer(
            deviceId: msg.deviceId,
            name: _hub!.name,
            deviceType: 'pc',
            host: _hub!.host,
            port: _hub!.port,
            fingerprint: srvFp,
          );
        });
      }
    } else if (msg.type == 'auth_result') {
      final ok = msg.fields['authenticated'] == true;
      if (ok && _hub != null) {
        await widget.platformBridge.configureBackgroundLink(
          peer: _hub!,
          deviceId: _deviceId,
          privateSeedB64: _privateSeed,
          role: 'pc',
        );
      }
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
        if (_hub != null) {
          await widget.platformBridge.configureBackgroundLink(
            peer: _hub!,
            deviceId: _deviceId,
            privateSeedB64: _privateSeed,
            role: 'pc',
          );
        }
        if (mounted) {
          setState(() => _authenticated = true);
          await _refreshLocalServerInfo();
        }
      } else if (!accepted && mounted) {
        final reason = (msg.fields['reason'] as String?) ??
            'Pairing rejected by PC Hub';
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(content: Text(reason)),
        );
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
      final mediaType = (msg.fields['media_type'] as String?) ?? 'video';
      final title = (msg.fields['title'] as String?) ??
          (mediaType == 'image' ? 'Image Cast' : 'LAN Media Stream');
      final action = msg.fields['action'] as String?;
      final encToken = msg.fields['encrypted_token'] as String?;
      if (action == 'stop') {
        _imageSlideshowController?.requestStop();
        return;
      }
      if (url != null && action == 'play' && mounted) {
        setState(() => _lastCastTitle = title);
        if (mediaType == 'image') {
          final nextSlide = ImageSlideData(
            streamUrl: url,
            title: title,
            encryptedToken: encToken,
            revision: ++_imageSlideRev,
          );
          if (_imageSlideshowOpen && _imageSlideshowController != null) {
            _imageSlideshowController!.updateSlide(nextSlide);
          } else {
            final ctrl = ImageSlideshowController(nextSlide);
            _imageSlideshowController = ctrl;
            _imageSlideshowOpen = true;
            Navigator.of(context)
                .push(
                  MaterialPageRoute(
                    builder: (_) => ImageSlideshowScreen(
                      controller: ctrl,
                      pcWsUri: _hub?.wsUri,
                      deviceId: _deviceId,
                      pairing: _pairing,
                    ),
                  ),
                )
                .whenComplete(() {
                  if (identical(_imageSlideshowController, ctrl)) {
                    _imageSlideshowOpen = false;
                    _imageSlideshowController = null;
                  }
                  ctrl.dispose();
                });
          }
        } else {
          _imageSlideshowController?.requestStop();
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
      final incomingVol = (msg.fields['volume'] as num?)?.toDouble();
      final incomingMuted = msg.fields['muted'] as bool?;
      if (mounted) {
        setState(() {
          if (target == 'phone' || target == 'pc') {
            _remoteMedia = Map<String, dynamic>.from(msg.fields);
          }
          if (incomingVol != null && incomingVol.isFinite) {
            _volume = incomingVol.clamp(0.0, 1.0);
          }
          if (incomingMuted != null) {
            _muted = incomingMuted;
          }
        });
      }
    } else if (msg.type == 'key_action') {
      final key = msg.fields['key'] as String? ?? '';
      _applyVirtualDpad(key);
    }
  }

  void _sendMediaAction(String action, {double? volume}) {
    final target = (_remoteMedia?['target'] as String?) ?? 'pc';
    if (_authenticated) {
      _wsClient.send(
        EcosystemMessage.mediaControl(
          deviceId: _deviceId,
          action: action,
          volume: volume,
          target: target,
        ),
      );
    }
    if (action == 'volume_mute') {
      setState(() => _muted = !_muted);
    } else if (action == 'set_volume' && volume != null) {
      setState(() {
        _volume = volume.clamp(0.0, 1.0);
        if (_volume > 0) _muted = false;
      });
    }
  }

  void _activateControl(int index) {
    switch (index) {
      case 0:
        _sendMediaAction('previous');
        break;
      case 1:
        _sendMediaAction('play_pause');
        break;
      case 2:
        _sendMediaAction('next');
        break;
      case 3:
        _sendMediaAction('volume_mute');
        break;
    }
  }

  void _applyVirtualDpad(String key) {
    if (key == 'DpadRight' || key == 'RightArrow') {
      setState(() => _focusedIndex = (_focusedIndex + 1).clamp(0, 3));
      _controlNodes[_focusedIndex].requestFocus();
    } else if (key == 'DpadLeft' || key == 'LeftArrow') {
      setState(() => _focusedIndex = (_focusedIndex - 1).clamp(0, 3));
      _controlNodes[_focusedIndex].requestFocus();
    } else if (key == 'DpadUp' || key == 'UpArrow') {
      _sendMediaAction('set_volume', volume: (_volume + 0.05).clamp(0.0, 1.0));
    } else if (key == 'DpadDown' || key == 'DownArrow') {
      _sendMediaAction('set_volume', volume: (_volume - 0.05).clamp(0.0, 1.0));
    } else if (key == 'DpadCenter' || key == 'Return') {
      _activateControl(_focusedIndex);
    }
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
    if (logical == LogicalKeyboardKey.arrowUp) {
      _applyVirtualDpad('DpadUp');
      return KeyEventResult.handled;
    }
    if (logical == LogicalKeyboardKey.arrowDown) {
      _applyVirtualDpad('DpadDown');
      return KeyEventResult.handled;
    }
    if (logical == LogicalKeyboardKey.select ||
        logical == LogicalKeyboardKey.enter) {
      _activateControl(_focusedIndex);
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  Future<void> _showManualConnectDialog() async {
    final hostCtrl = TextEditingController(text: _hub?.host ?? '');
    final pinCtrl = TextEditingController();
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Pair PC Hub'),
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
              decoration: const InputDecoration(labelText: '6-digit PIN'),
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
            child: const Text('Pair'),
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

  String _formatPin(String raw) {
    if (raw.length == 6) {
      return '${raw.substring(0, 3)} ${raw.substring(3)}';
    }
    return raw.isEmpty ? '--- ---' : raw;
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _pinPollTimer?.cancel();
    _linkGrace.dispose();
    _incomingSub?.cancel();
    _localPeerSub?.cancel();
    _peersSub?.cancel();
    _connSub?.cancel();
    _pairHubSub?.cancel();
    for (final node in _controlNodes) {
      node.dispose();
    }
    _discovery.dispose();
    _wsClient.dispose();
    _imageSlideshowController?.requestStop();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final rawLinked = _authenticated || _phoneActive;
    _linkGrace.update(rawLinked);
    final isLinked = _linkGrace.displayConnected;
    final isPaired = rawLinked || _hub != null;
    final allTvStepsComplete =
        _authenticated && _tvNotifAccessEnabled && _tvAccessibilityEnabled;
    final showSetupOverlay = shouldShowTvChecklist(
      isPaired: isPaired,
      notifAccessEnabled: _tvNotifAccessEnabled,
      accessibilityEnabled: _tvAccessibilityEnabled,
      dismissed: _setupDismissed,
      forceOpen: _forceShowSetup,
    );

    final status = (_remoteMedia?['status'] as String?) ?? 'stopped';
    final isPlaying = status == 'playing';
    final rawTitle = (_remoteMedia?['title'] as String?)?.trim() ?? '';
    final rawArtist = (_remoteMedia?['artist'] as String?)?.trim() ?? '';
    final rawPlayer = (_remoteMedia?['player'] as String?)?.trim() ?? '';

    final displayTitle = rawTitle.isNotEmpty
        ? formatClipPreview(rawTitle, maxChars: 42)
        : (_lastCastTitle.isNotEmpty
            ? middleTruncate(_lastCastTitle, maxChars: 38)
            : 'Ready to play');
    final displaySubtitle = rawTitle.isNotEmpty
        ? [rawArtist, rawPlayer].where((s) => s.isNotEmpty).join(' · ')
        : (isLinked ? 'Control playback with D-pad' : 'Waiting for hub');

    final volPct = (_volume * 100).round();

    return Scaffold(
      backgroundColor: cs.surface,
      body: Stack(
        children: [
          Focus(
            onKeyEvent: _handleTvKey,
            child: SafeArea(
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: 64, vertical: 44),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    // Connection status badge (minimal)
                    Row(
                      children: [
                        Container(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 18,
                            vertical: 10,
                          ),
                          decoration: BoxDecoration(
                            color: cs.surfaceContainerHigh,
                            borderRadius: BorderRadius.circular(999),
                          ),
                          child: Row(
                            mainAxisSize: MainAxisSize.min,
                            children: [
                              EcosystemStatusDot(connected: isLinked, size: 12),
                              const SizedBox(width: 10),
                              Text(
                                isLinked ? 'Connected' : 'Discovering…',
                                style: TextStyle(
                                  fontSize: 18,
                                  fontWeight: FontWeight.w800,
                                  color: cs.onSurface,
                                ),
                              ),
                            ],
                          ),
                        ),
                        if (!allTvStepsComplete && !showSetupOverlay) ...[
                          const SizedBox(width: 14),
                          ActionChip(
                            key: const Key('tv_reopen_setup_btn'),
                            backgroundColor: cs.surfaceContainerHigh,
                            side: BorderSide.none,
                            avatar: Icon(
                              Icons.checklist_rounded,
                              size: 18,
                              color: cs.primary,
                            ),
                            label: Text(
                              'Setup',
                              style: TextStyle(
                                fontSize: 15,
                                fontWeight: FontWeight.w700,
                                color: cs.onSurface,
                              ),
                            ),
                            onPressed: () {
                              setState(() => _forceShowSetup = true);
                            },
                          ),
                        ],
                      ],
                    ),

                    const Spacer(),

                    // Large 10-foot Now Playing
                    Row(
                      crossAxisAlignment: CrossAxisAlignment.end,
                      children: [
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Text(
                                displayTitle,
                                maxLines: 2,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                  fontSize: 56,
                                  height: 1.05,
                                  fontWeight: FontWeight.w900,
                                  letterSpacing: -1.4,
                                  color: cs.onSurface,
                                ),
                              ),
                              if (displaySubtitle.isNotEmpty) ...[
                                const SizedBox(height: 12),
                                Text(
                                  displaySubtitle,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: TextStyle(
                                    fontSize: 24,
                                    fontWeight: FontWeight.w600,
                                    color: cs.onSurfaceVariant,
                                  ),
                                ),
                              ],
                            ],
                          ),
                        ),
                        const SizedBox(width: 24),
                        MiniEqualizerBars(
                          playing: isPlaying,
                          color: cs.primary,
                          height: 44,
                        ),
                      ],
                    ),

                    const SizedBox(height: 44),

                    // 4 D-pad focusable buttons (zero animation on focus switches)
                    Row(
                      children: [
                        _tvControlButton(
                          cs: cs,
                          index: 0,
                          icon: Icons.skip_previous_rounded,
                          label: 'Prev',
                        ),
                        const SizedBox(width: 20),
                        _tvControlButton(
                          cs: cs,
                          index: 1,
                          icon: isPlaying
                              ? Icons.pause_rounded
                              : Icons.play_arrow_rounded,
                          label: isPlaying ? 'Pause' : 'Play/Pause',
                          isPrimary: true,
                        ),
                        const SizedBox(width: 20),
                        _tvControlButton(
                          cs: cs,
                          index: 2,
                          icon: Icons.skip_next_rounded,
                          label: 'Next',
                        ),
                        const SizedBox(width: 20),
                        _tvControlButton(
                          cs: cs,
                          index: 3,
                          icon: _muted
                              ? Icons.volume_off_rounded
                              : Icons.volume_up_rounded,
                          label: _muted ? 'Unmute' : 'Mute',
                        ),
                      ],
                    ),

                    const SizedBox(height: 44),

                    // Wide volume bar (zero animation on updates, unobstructed percentage)
                    Row(
                      children: [
                        Icon(
                          _muted || volPct == 0
                              ? Icons.volume_off_rounded
                              : Icons.volume_up_rounded,
                          size: 32,
                          color: _muted ? cs.tertiary : cs.onSurfaceVariant,
                        ),
                        const SizedBox(width: 20),
                        Expanded(
                          child: ClipRRect(
                            borderRadius: BorderRadius.circular(999),
                            child: SizedBox(
                              height: 18,
                              child: Stack(
                                children: [
                                  Positioned.fill(
                                    child: ColoredBox(
                                      color: cs.surfaceContainerHighest,
                                    ),
                                  ),
                                  FractionallySizedBox(
                                    widthFactor: _muted ? 0.0 : _volume.clamp(0.0, 1.0),
                                    heightFactor: 1.0,
                                    child: ColoredBox(color: cs.primary),
                                  ),
                                ],
                              ),
                            ),
                          ),
                        ),
                        const SizedBox(width: 20),
                        SizedBox(
                          width: 96,
                          child: Text(
                            _muted ? 'Muted' : '$volPct%',
                            textAlign: TextAlign.right,
                            maxLines: 1,
                            softWrap: false,
                            style: TextStyle(
                              fontSize: 24,
                              fontWeight: FontWeight.w800,
                              fontFeatures: const [FontFeature.tabularFigures()],
                              color: cs.onSurface,
                            ),
                          ),
                        ),
                      ],
                    ),

                    const Spacer(),
                  ],
                ),
              ),
            ),
          ),

          // Minimal 3-step setup checklist overlay — ONLY when incomplete
          if (showSetupOverlay)
            Positioned.fill(
              child: TvSetupChecklistOverlay(
                isPaired: isPaired,
                isPcPaired: _authenticated,
                notifAccessEnabled: _tvNotifAccessEnabled,
                accessibilityEnabled: _tvAccessibilityEnabled,
                pinDisplay: _formatPin(_localPin),
                fingerprint: _localFingerprint,
                pairingRemainingSecs: _localPairingRemaining,
                pairingOpen: _localPairingOpen,
                onPairByIpPin: _showManualConnectDialog,
                onOpenNotificationSettings: () {
                  widget.platformBridge.openNotificationListenerSettings();
                },
                onOpenAccessibilitySettings: () {
                  widget.platformBridge.openAccessibilitySettings();
                },
                onDismiss: _dismissTvSetup,
              ),
            ),
        ],
      ),
    );
  }

  Widget _tvControlButton({
    required ColorScheme cs,
    required int index,
    required IconData icon,
    required String label,
    bool isPrimary = false,
  }) {
    final focused = _focusedIndex == index;
    final bg = isPrimary ? cs.primary : cs.surfaceContainerHigh;
    final fg = isPrimary ? cs.onPrimary : cs.onSurface;
    return Expanded(
      child: Focus(
        focusNode: _controlNodes[index],
        onFocusChange: (hasFocus) {
          if (hasFocus && _focusedIndex != index) {
            setState(() => _focusedIndex = index);
          }
        },
        child: GestureDetector(
          onTap: () {
            setState(() => _focusedIndex = index);
            _controlNodes[index].requestFocus();
            _activateControl(index);
          },
          // Zero animation on D-pad focus switch — plain Container (Duration.zero)
          child: Container(
            height: 112,
            decoration: BoxDecoration(
              color: bg,
              borderRadius: BorderRadius.circular(28),
              border: Border.all(
                color: focused ? cs.onSurface : Colors.transparent,
                width: focused ? 4 : 0,
              ),
            ),
            child: Column(
              mainAxisAlignment: MainAxisAlignment.center,
              children: [
                Icon(icon, size: 42, color: fg),
                const SizedBox(height: 6),
                Text(
                  label,
                  maxLines: 1,
                  style: TextStyle(
                    fontSize: 20,
                    fontWeight: FontWeight.w800,
                    color: fg,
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
