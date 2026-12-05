import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';
import 'package:web_socket_channel/io.dart';

import 'pairing_service.dart';
import 'protocol.dart';
import 'secure_channel.dart';

/// Loopback (`127.0.0.1`) decrypting proxy for end-to-end AEAD-encrypted LAN TV casting.
///
/// Opens an authenticated WebSocket to the PC Hub on `:8900`, requests
/// `stream_open { stream_kind: "cast_out", token }`, decrypts each incoming
/// `[u32 counter][ChaCha20-Poly1305 ciphertext]` binary chunk in strict order,
/// and pipes plaintext bytes to `media_kit` over `http://127.0.0.1:<port>/stream`.
class EncryptedCastProxy {
  final String deviceId;
  final Uri pcWsUri;
  final String castToken;
  final PairingService pairing;

  HttpServer? _server;
  IOWebSocketChannel? _activeWs;

  EncryptedCastProxy({
    required this.deviceId,
    required this.pcWsUri,
    required this.castToken,
    required this.pairing,
  });

  Future<String> start() async {
    final server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
    _server = server;
    server.listen(_handleRequest);
    return 'http://127.0.0.1:${server.port}/stream';
  }

  Future<void> _handleRequest(HttpRequest req) async {
    req.response.statusCode = HttpStatus.ok;
    req.response.headers.set(HttpHeaders.contentTypeHeader, 'application/octet-stream');
    req.response.headers.set('Cache-Control', 'no-store');

    IOWebSocketChannel? ws;
    SecureChannelDart? channel;
    final done = Completer<void>();

    try {
      ws = IOWebSocketChannel.connect(pcWsUri);
      _activeWs = ws;

      Future<void> sendEncrypted(EcosystemMessage msg) async {
        final ch = channel;
        final sock = ws;
        if (ch == null || sock == null) return;
        final (c, ct) = await ch.encryptText(msg.encode());
        sock.sink.add(
          EcosystemMessage.encryptedFrame(
            deviceId: deviceId,
            counter: c,
            ciphertext: ct,
          ).encode(),
        );
      }

      ws.stream.listen(
        (raw) async {
          if (raw is Uint8List || raw is List<int>) {
            final bytes = raw is Uint8List ? raw : Uint8List.fromList(raw as List<int>);
            final ch = channel;
            if (ch == null || bytes.length < 4 + 16) return;
            final counter = ByteData.sublistView(bytes, 0, 4).getUint32(0, Endian.big);
            final ct = bytes.sublist(4);
            try {
              final plain = await ch.openBytes(counter, ct);
              if (plain.isNotEmpty) {
                req.response.add(plain);
              }
            } catch (_) {
              ws?.sink.close();
            }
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
                ws?.sink.close();
                return;
              }
              final pinned = await pairing.getPinnedPeerPublicKey(outer.deviceId);
              if (pinned == null || pinned != srvPubB64) {
                ws?.sink.close();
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
              if (!sigOk) {
                ws?.sink.close();
                return;
              }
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
              ws?.sink.add(
                EcosystemMessage.keyExchange(
                  deviceId: deviceId,
                  ephemeralPubkey: cliEphB64,
                  clientNonce: cliNonceB64,
                  proto: ProtocolVersion.current,
                  caps: kDefaultClientCaps,
                ).encode(),
              );
              channel = ch;
              final sig = await pairing.signBytesBase64(ch.channelBinding);
              await sendEncrypted(
                EcosystemMessage.authResponse(deviceId: deviceId, signature: sig),
              );
            } else if (outer.type == 'encrypted_frame' && channel != null) {
              final c = (outer.fields['counter'] as num).toInt();
              final ct = outer.fields['ciphertext'] as String;
              final pt = await channel!.decryptText(c, ct);
              final inner = EcosystemMessage.fromJson(
                jsonDecode(pt) as Map<String, dynamic>,
              );
              if (inner.type == 'auth_result' &&
                  inner.fields['authenticated'] == true) {
                await sendEncrypted(
                  EcosystemMessage.streamOpen(
                    deviceId: deviceId,
                    streamKind: 'cast_out',
                    token: castToken,
                  ),
                );
              }
            }
          } catch (_) {}
        },
        onError: (_) {
          if (!done.isCompleted) done.complete();
        },
        onDone: () {
          if (!done.isCompleted) done.complete();
        },
      );

      await done.future;
    } catch (_) {
    } finally {
      try {
        await req.response.close();
      } catch (_) {}
      try {
        await ws?.sink.close();
      } catch (_) {}
    }
  }

  Future<void> dispose() async {
    try {
      await _activeWs?.sink.close();
    } catch (_) {}
    _activeWs = null;
    try {
      await _server?.close(force: true);
    } catch (_) {}
    _server = null;
  }
}
