import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';
import 'package:flutter/material.dart';
import 'package:web_socket_channel/io.dart';
import '../core/clipboard_bridge.dart';
import '../core/pairing_service.dart';
import '../core/protocol.dart';
import '../core/secure_channel.dart';
import '../core/ws_client.dart';

/// Encrypted Sidecar / Second Screen mirror for KDE Plasma Wayland.
///
/// Opens a dedicated AEAD WebSocket (`stream_open { stream_kind: "screen_out" }`),
/// decrypts incoming 30-60 fps JPEG frames, and supports:
/// - Single-finger pan -> PC cursor movement
/// - Tap -> Left click | Long-press -> Right click
/// - Two-finger vertical drag -> Smooth PC scroll (`mouse_scroll`)
/// - Optional synchronized PipeWire `Ecosystem_Audio` playback
/// - Quick keyboard typing sheet
class SidecarScreen extends StatefulWidget {
  final String deviceId;
  final DiscoveredPeer pcPeer;
  final PairingService pairing;
  final EcosystemWsClient controlWs;
  final PlatformBridge? platformBridge;

  const SidecarScreen({
    super.key,
    required this.deviceId,
    required this.pcPeer,
    required this.pairing,
    required this.controlWs,
    this.platformBridge,
  });

  @override
  State<SidecarScreen> createState() => _SidecarScreenState();
}

class _SidecarScreenState extends State<SidecarScreen> {
  IOWebSocketChannel? _ws;
  StreamSubscription? _sub;
  SecureChannelDart? _channel;
  Uint8List? _frameBytes;
  String _status = 'Connecting encrypted Sidecar display...';
  int _frameCount = 0;
  bool _audioSynced = false;
  Offset? _lastFocalPoint;

  @override
  void initState() {
    super.initState();
    _connect();
  }

  Future<void> _connect() async {
    try {
      final ws = IOWebSocketChannel.connect(widget.pcPeer.wsUri);
      _ws = ws;
      _sub = ws.stream.listen(
        _onRawMessage,
        onError: (e) {
          if (mounted) setState(() => _status = 'Stream error: $e');
        },
        onDone: () {
          if (mounted) setState(() => _status = 'Sidecar disconnected');
        },
      );
    } catch (e) {
      if (mounted) setState(() => _status = 'Failed to connect: $e');
    }
  }

  Future<void> _onRawMessage(dynamic raw) async {
    if (raw is Uint8List || raw is List<int>) {
      final bytes = raw is Uint8List ? raw : Uint8List.fromList(raw as List<int>);
      final ch = _channel;
      if (ch == null || bytes.length < 4 + 16) return;
      final counter = ByteData.sublistView(bytes, 0, 4).getUint32(0, Endian.big);
      final ct = bytes.sublist(4);
      try {
        final jpeg = await ch.openBytes(counter, ct);
        if (mounted) {
          setState(() {
            _frameBytes = jpeg;
            _frameCount += 1;
            _status = 'Live Sidecar · $_frameCount frames';
          });
        }
      } catch (_) {}
      return;
    }

    if (raw is! String) return;
    try {
      final outer = EcosystemMessage.fromJson(
        jsonDecode(raw) as Map<String, dynamic>,
      );

      if (outer.type == 'auth_challenge') {
        final nonceB64 = outer.fields['nonce'] as String?;
        final srvEphB64 = outer.fields['ephemeral_pubkey'] as String?;
        final srvPubB64 = outer.fields['server_pubkey'] as String?;
        final srvSigB64 = outer.fields['server_signature'] as String?;
        if (nonceB64 == null ||
            srvEphB64 == null ||
            srvPubB64 == null ||
            srvSigB64 == null) {
          return;
        }
        final pinned = await widget.pairing.getPinnedPeerPublicKey(outer.deviceId);
        if (pinned == null || pinned != srvPubB64) {
          if (mounted) setState(() => _status = 'Unpinned PC key');
          return;
        }
        final srvNonce = base64Decode(nonceB64);
        final srvEph = base64Decode(srvEphB64);
        final srvPub = base64Decode(srvPubB64);
        final srvProto = ProtocolVersion.tryFromJson(outer.fields['proto']);
        final srvCaps = (outer.fields['caps'] as List?)?.cast<String>();
        final srvHelloHash = (srvProto != null && srvCaps != null)
            ? await SecureChannelDart.helloCapsHash(srvProto, srvCaps)
            : null;
        final sigOk = await SecureChannelDart.verifyServerHandshake(
          serverDeviceId: outer.deviceId,
          serverPubKeyB64: srvPubB64,
          serverNonce: srvNonce,
          serverEphemeralPub: srvEph,
          serverSignatureB64: srvSigB64,
          serverHelloHash: srvHelloHash,
        );
        if (!sigOk) return;

        final cliHelloHash = await SecureChannelDart.helloCapsHash(
          ProtocolVersion.current,
          kDefaultClientCaps,
        );
        final (ch, cliEphB64, cliNonceB64) =
            await SecureChannelDart.establishClientChannel(
          serverDeviceId: outer.deviceId,
          serverEd25519Pub: srvPub,
          serverNonce: srvNonce,
          serverX25519Pub: srvEph,
          serverHelloHash: srvHelloHash,
          clientHelloHash: srvHelloHash != null ? cliHelloHash : null,
        );
        _ws?.sink.add(
          EcosystemMessage.keyExchange(
            deviceId: widget.deviceId,
            ephemeralPubkey: cliEphB64,
            clientNonce: cliNonceB64,
            proto: ProtocolVersion.current,
            caps: kDefaultClientCaps,
          ).encode(),
        );
        _channel = ch;

        final sig = await widget.pairing.signBytesBase64(ch.channelBinding);
        await _sendEncrypted(
          EcosystemMessage.authResponse(
            deviceId: widget.deviceId,
            signature: sig,
          ),
        );
        return;
      }

      if (outer.type == 'encrypted_frame' && _channel != null) {
        final c = (outer.fields['counter'] as num).toInt();
        final ct = outer.fields['ciphertext'] as String;
        final pt = await _channel!.decryptText(c, ct);
        final inner = EcosystemMessage.fromJson(
          jsonDecode(pt) as Map<String, dynamic>,
        );
        if (inner.type == 'auth_result' && inner.fields['authenticated'] == true) {
          await _sendEncrypted(
            EcosystemMessage.streamOpen(
              deviceId: widget.deviceId,
              streamKind: 'screen_out',
              fps: 30,
            ),
          );
          if (mounted) setState(() => _status = 'Receiving encrypted frames...');
        }
      }
    } catch (_) {}
  }

  Future<void> _sendEncrypted(EcosystemMessage msg) async {
    final ch = _channel;
    if (ch == null) return;
    final (counter, ct) = await ch.encryptText(msg.encode());
    _ws?.sink.add(
      EcosystemMessage.encryptedFrame(
        deviceId: widget.deviceId,
        counter: counter,
        ciphertext: ct,
      ).encode(),
    );
  }

  Future<void> _toggleAudioSync() async {
    final bridge = widget.platformBridge;
    if (bridge == null) return;
    if (_audioSynced) {
      await bridge.stopAudioReceive();
      if (mounted) setState(() => _audioSynced = false);
    } else {
      final ok = await bridge.startAudioReceive();
      if (mounted) setState(() => _audioSynced = ok);
    }
  }

  Future<void> _openKeyboardSheet() async {
    final cs = Theme.of(context).colorScheme;
    final ctrl = TextEditingController();
    await showModalBottomSheet(
      context: context,
      isScrollControlled: true,
      backgroundColor: cs.surfaceContainerLow,
      builder: (ctx) => Padding(
        padding: EdgeInsets.only(
          left: 16,
          right: 16,
          top: 16,
          bottom: MediaQuery.of(ctx).viewInsets.bottom + 16,
        ),
        child: Row(
          children: [
            Expanded(
              child: TextField(
                controller: ctrl,
                autofocus: true,
                style: TextStyle(color: cs.onSurface),
                decoration: InputDecoration(
                  hintText: 'Type text directly to PC...',
                  hintStyle: TextStyle(color: cs.onSurfaceVariant),
                  border: const OutlineInputBorder(),
                ),
                onSubmitted: (val) {
                  if (val.isNotEmpty) {
                    widget.controlWs.send(
                      EcosystemMessage.textInput(widget.deviceId, val),
                    );
                  }
                  Navigator.pop(ctx);
                },
              ),
            ),
            const SizedBox(width: 8),
            FilledButton(
              onPressed: () {
                final val = ctrl.text;
                if (val.isNotEmpty) {
                  widget.controlWs.send(
                    EcosystemMessage.textInput(widget.deviceId, val),
                  );
                }
                Navigator.pop(ctx);
              },
              child: const Text('Send'),
            ),
          ],
        ),
      ),
    );
  }

  @override
  void dispose() {
    if (_audioSynced) {
      widget.platformBridge?.stopAudioReceive();
    }
    widget.controlWs.send(
      EcosystemMessage.displayStreamControl(
        deviceId: widget.deviceId,
        action: 'stop',
      ),
    );
    _sub?.cancel();
    _ws?.sink.close();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    return Scaffold(
      backgroundColor: Colors.black,
      appBar: AppBar(
        backgroundColor: cs.surfaceContainerHigh,
        foregroundColor: cs.onSurface,
        title: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              'Sidecar · ${widget.pcPeer.name}',
              style: const TextStyle(fontSize: 16, fontWeight: FontWeight.w800),
            ),
            Text(
              '$_status · 2-finger scroll · Hold = Right-click',
              style: TextStyle(fontSize: 11, color: cs.primary),
            ),
          ],
        ),
        actions: [
          if (widget.platformBridge != null)
            IconButton(
              tooltip: _audioSynced ? 'Mute Sidecar Audio' : 'Sync PC Audio',
              icon: Icon(
                _audioSynced ? Icons.volume_up_rounded : Icons.volume_off_rounded,
                color: _audioSynced ? cs.primary : cs.onSurfaceVariant,
              ),
              onPressed: _toggleAudioSync,
            ),
          IconButton(
            tooltip: 'Type on PC',
            icon: const Icon(Icons.keyboard_rounded),
            onPressed: _openKeyboardSheet,
          ),
        ],
      ),
      body: GestureDetector(
        onTap: () {
          widget.controlWs.send(EcosystemMessage.mouseClick(widget.deviceId));
        },
        onLongPress: () {
          widget.controlWs.send(
            EcosystemMessage.mouseClick(widget.deviceId, button: 'right'),
          );
        },
        onScaleStart: (details) {
          _lastFocalPoint = details.localFocalPoint;
        },
        onScaleUpdate: (details) {
          final prev = _lastFocalPoint;
          _lastFocalPoint = details.localFocalPoint;
          if (prev == null) return;
          final delta = details.localFocalPoint - prev;
          if (details.pointerCount >= 2) {
            // Two-finger smooth scroll on PC
            widget.controlWs.send(
              EcosystemMessage.mouseScroll(
                widget.deviceId,
                -delta.dy * 0.45,
                dx: delta.dx * 0.45,
              ),
            );
          } else {
            widget.controlWs.send(
              EcosystemMessage.mouseMove(
                widget.deviceId,
                delta.dx * 1.8,
                delta.dy * 1.8,
              ),
            );
          }
        },
        onScaleEnd: (_) {
          _lastFocalPoint = null;
        },
        child: Center(
          child: _frameBytes != null
              ? Image.memory(
                  _frameBytes!,
                  gaplessPlayback: true,
                  fit: BoxFit.contain,
                )
              : Column(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    CircularProgressIndicator(color: cs.primary),
                    const SizedBox(height: 16),
                    Text(
                      _status,
                      style: const TextStyle(color: Colors.white70),
                    ),
                  ],
                ),
        ),
      ),
    );
  }
}
