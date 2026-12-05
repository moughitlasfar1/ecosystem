import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';
import 'package:flutter/material.dart';
import 'package:web_socket_channel/io.dart';
import '../core/pairing_service.dart';
import '../core/protocol.dart';
import '../core/secure_channel.dart';
import '../core/ws_client.dart';

/// Encrypted Sidecar / Second Screen mirror for KDE Plasma Wayland.
///
/// Opens a dedicated AEAD WebSocket (`stream_open { stream_kind: "screen_out" }`),
/// decrypts incoming JPEG frames, and forwards touch drags/taps as PC mouse input.
class SidecarScreen extends StatefulWidget {
  final String deviceId;
  final DiscoveredPeer pcPeer;
  final PairingService pairing;
  final EcosystemWsClient controlWs;

  const SidecarScreen({
    super.key,
    required this.deviceId,
    required this.pcPeer,
    required this.pairing,
    required this.controlWs,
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
              fps: 10,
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

  @override
  void dispose() {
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
    return Scaffold(
      backgroundColor: const Color(0xFF141115),
      appBar: AppBar(
        backgroundColor: const Color(0xFF1F191C),
        foregroundColor: Colors.white,
        title: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              'Sidecar · ${widget.pcPeer.name}',
              style: const TextStyle(fontSize: 16, fontWeight: FontWeight.w800),
            ),
            Text(
              _status,
              style: const TextStyle(fontSize: 11, color: Color(0xFFFFCDBD)),
            ),
          ],
        ),
      ),
      body: GestureDetector(
        onTap: () {
          widget.controlWs.send(EcosystemMessage.mouseClick(widget.deviceId));
        },
        onDoubleTap: () {
          widget.controlWs.send(
            EcosystemMessage.mouseClick(widget.deviceId, button: 'right'),
          );
        },
        onPanUpdate: (details) {
          widget.controlWs.send(
            EcosystemMessage.mouseMove(
              widget.deviceId,
              details.delta.dx * 1.8,
              details.delta.dy * 1.8,
            ),
          );
        },
        child: Center(
          child: _frameBytes != null
              ? InteractiveViewer(
                  minScale: 1.0,
                  maxScale: 4.0,
                  child: Image.memory(
                    _frameBytes!,
                    gaplessPlayback: true,
                    fit: BoxFit.contain,
                  ),
                )
              : Column(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    const CircularProgressIndicator(color: Color(0xFFA63B1F)),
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
