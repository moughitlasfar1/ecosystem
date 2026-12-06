import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';
import 'package:cryptography/cryptography.dart';
import 'package:ecosystem_mobile_tv_client/core/protocol.dart';
import 'package:ecosystem_mobile_tv_client/core/secure_channel.dart';
import 'package:flutter_test/flutter_test.dart';

Uint8List _hexDecode(String hex) {
  final out = Uint8List(hex.length ~/ 2);
  for (var i = 0; i < out.length; i++) {
    out[i] = int.parse(hex.substring(i * 2, i * 2 + 2), radix: 16);
  }
  return out;
}

String _hexEncode(List<int> bytes) =>
    bytes.map((b) => b.toRadixString(16).padLeft(2, '0')).join();

void main() {
  test('Server handshake Ed25519 signature verifies with hello_hash and rejects tampering', () async {
    final ed = Ed25519();
    final srvKeyPair = await ed.newKeyPair();
    final srvPub = await srvKeyPair.extractPublicKey();
    final srvPubB64 = base64Encode(srvPub.bytes);

    final srvNonce = SecureChannelDart.generateRandomBytes(32);
    final srvEph = SecureChannelDart.generateRandomBytes(32);
    final helloHash = await SecureChannelDart.helloCapsHash(
      ProtocolVersion.current,
      kDefaultClientCaps,
    );
    final transcript = SecureChannelDart.serverHandshakeTranscript(
      'pc-1',
      srvNonce,
      srvEph,
      serverHelloHash: helloHash,
    );
    final sig = await ed.sign(transcript, keyPair: srvKeyPair);
    final sigB64 = base64Encode(sig.bytes);

    expect(
      await SecureChannelDart.verifyServerHandshake(
        serverDeviceId: 'pc-1',
        serverPubKeyB64: srvPubB64,
        serverNonce: srvNonce,
        serverEphemeralPub: srvEph,
        serverSignatureB64: sigB64,
        serverHelloHash: helloHash,
      ),
      isTrue,
    );

    // Tampered caps (stripped files.v2) MUST fail signature verification
    final tamperedHash = await SecureChannelDart.helloCapsHash(
      ProtocolVersion.current,
      const ['input', 'clipboard'],
    );
    expect(
      await SecureChannelDart.verifyServerHandshake(
        serverDeviceId: 'pc-1',
        serverPubKeyB64: srvPubB64,
        serverNonce: srvNonce,
        serverEphemeralPub: srvEph,
        serverSignatureB64: sigB64,
        serverHelloHash: tamperedHash,
      ),
      isFalse,
    );
  });

  test('Reproduces shared proto/test-vectors/secure_channel.json byte-for-byte', () async {
    final vecFile = File('../proto/test-vectors/secure_channel.json');
    expect(vecFile.existsSync(), isTrue);
    final v = jsonDecode(vecFile.readAsStringSync()) as Map<String, dynamic>;

    final serverId = v['server_device_id'] as String;
    final srvEdPub = _hexDecode(v['server_ed25519_pub_hex'] as String);
    final srvEdB64 = v['server_ed25519_pub_b64'] as String;
    final srvXPriv = _hexDecode(v['server_x25519_priv_hex'] as String);
    final cliXPriv = _hexDecode(v['client_x25519_priv_hex'] as String);
    final srvNonce = _hexDecode(v['server_nonce_hex'] as String);
    final cliNonce = _hexDecode(v['client_nonce_hex'] as String);
    final srvCaps = (v['server_caps'] as List).cast<String>();
    final cliCaps = (v['client_caps'] as List).cast<String>();

    expect(canonicalHelloJson(ProtocolVersion.current, srvCaps), v['server_hello_canonical']);
    expect(canonicalHelloJson(ProtocolVersion.current, cliCaps), v['client_hello_canonical']);

    final sh = await SecureChannelDart.helloCapsHash(ProtocolVersion.current, srvCaps);
    final ch = await SecureChannelDart.helloCapsHash(ProtocolVersion.current, cliCaps);
    expect(_hexEncode(sh), v['server_hello_hash_hex']);
    expect(_hexEncode(ch), v['client_hello_hash_hex']);

    final x25519 = X25519();
    final srvKp = await x25519.newKeyPairFromSeed(srvXPriv);
    final cliKp = await x25519.newKeyPairFromSeed(cliXPriv);
    final srvPub = await srvKp.extractPublicKey();
    final cliPub = await cliKp.extractPublicKey();

    expect(_hexEncode(srvPub.bytes), v['server_x25519_pub_hex']);
    expect(_hexEncode(cliPub.bytes), v['client_x25519_pub_hex']);

    expect(
      await SecureChannelDart.verifyServerHandshake(
        serverDeviceId: serverId,
        serverPubKeyB64: srvEdB64,
        serverNonce: srvNonce,
        serverEphemeralPub: srvPub.bytes,
        serverSignatureB64: v['server_signature_v11_b64'] as String,
        serverHelloHash: sh,
      ),
      isTrue,
    );

    final bindingV10 = await SecureChannelDart.computeChannelBinding(
      serverDeviceId: serverId,
      serverEd25519Pub: srvEdPub,
      serverNonce: srvNonce,
      clientNonce: cliNonce,
      serverX25519Pub: srvPub.bytes,
      clientX25519Pub: cliPub.bytes,
    );
    expect(_hexEncode(bindingV10), v['channel_binding_v10_hex']);
    expect(SecureChannelDart.shortAuthCode(bindingV10), v['short_auth_code_v10']);

    final cliCh = await SecureChannelDart.deriveChannelFromKeyPair(
      isServer: false,
      myKeyPair: cliKp,
      peerX25519Pub: srvPub.bytes,
      serverDeviceId: serverId,
      serverEd25519Pub: srvEdPub,
      serverNonce: srvNonce,
      clientNonce: cliNonce,
      serverHelloHash: sh,
      clientHelloHash: ch,
    );
    final srvCh = await SecureChannelDart.deriveChannelFromKeyPair(
      isServer: true,
      myKeyPair: srvKp,
      peerX25519Pub: cliPub.bytes,
      serverDeviceId: serverId,
      serverEd25519Pub: srvEdPub,
      serverNonce: srvNonce,
      clientNonce: cliNonce,
      serverHelloHash: sh,
      clientHelloHash: ch,
    );

    expect(_hexEncode(cliCh.channelBinding), v['channel_binding_v11_hex']);
    expect(cliCh.authCode, v['short_auth_code_v11']);

    for (final frame in (v['c2s_frames'] as List).cast<Map<String, dynamic>>()) {
      final pt = frame['plaintext_utf8'] as String;
      final (c, ctB64) = await cliCh.encryptText(pt);
      expect(c, frame['counter']);
      expect(ctB64, frame['ciphertext_b64']);
      expect(await srvCh.decryptText(c, ctB64), pt);
    }

    final s0 = (v['s2c_frames'] as List)[0] as Map<String, dynamic>;
    final (sc0, sct0) = await srvCh.encryptText(s0['plaintext_utf8'] as String);
    expect(sc0, 0);
    expect(sct0, s0['ciphertext_b64']);
    expect(await cliCh.decryptText(sc0, sct0), s0['plaintext_utf8']);

    final s1 = (v['s2c_frames'] as List)[1] as Map<String, dynamic>;
    final rawPt = _hexDecode(s1['plaintext_hex'] as String);
    final (sc1, sct1) = await srvCh.sealBytes(rawPt);
    expect(sc1, 1);
    expect(_hexEncode(sct1), s1['ciphertext_hex']);
    expect(await cliCh.openBytes(sc1, sct1), equals(rawPt));
  });

  test('QR pairing URI preserves pinned SHA-256 fingerprint', () {
    final parsed = PairingQrPayload.tryParse(
      'ecosystem://pair?host=192.168.1.6&port=8900&pin=482910&id=pc-1&name=Workstation&fp=3fc4c9e7461006e4',
    );
    expect(parsed, isNotNull);
    expect(parsed!.pin, '482910');
    expect(parsed.peer.fingerprint, '3fc4c9e7461006e4');
    expect(parsed.peer.host, '192.168.1.6');
  });

  test('Continuity v1.0+ wire factories serialize required schema fields cleanly', () {
    final tel = jsonDecode(
      EcosystemMessage.deviceTelemetry(
        deviceId: 'phone-1',
        deviceType: 'phone',
        batteryPct: 82,
        charging: true,
        wifiRssi: -55,
      ).encode(),
    ) as Map<String, dynamic>;
    expect(tel['type'], 'device_telemetry');
    expect(tel['battery_pct'], 82);
    expect(tel['charging'], isTrue);

    final ptr = jsonDecode(
      EcosystemMessage.remotePointer(
        deviceId: 'pc-1',
        action: 'tap',
        target: 'phone',
        x: 0.4,
        y: 0.6,
      ).encode(),
    ) as Map<String, dynamic>;
    expect(ptr['type'], 'remote_pointer');
    expect(ptr['action'], 'tap');
    expect(ptr['x'], 0.4);

    final qa = jsonDecode(
      EcosystemMessage.deviceQuickAction(
        deviceId: 'pc-1',
        action: 'toggle_flashlight',
        target: 'phone',
      ).encode(),
    ) as Map<String, dynamic>;
    expect(qa['type'], 'device_quick_action');
    expect(qa['action'], 'toggle_flashlight');

    final stor = jsonDecode(
      EcosystemMessage.storageListRequest(
        deviceId: 'pc-1',
        requestId: 'req-42',
        folder: 'camera',
        action: 'pull',
        relPath: 'IMG_001.jpg',
      ).encode(),
    ) as Map<String, dynamic>;
    expect(stor['type'], 'storage_list_request');
    expect(stor['folder'], 'camera');
    expect(stor['rel_path'], 'IMG_001.jpg');

    final castStream = jsonDecode(
      EcosystemMessage.streamOpen(
        deviceId: 'tv-1',
        streamKind: 'cast_out',
        token: 'tok-abc',
      ).encode(),
    ) as Map<String, dynamic>;
    expect(castStream['type'], 'stream_open');
    expect(castStream['stream_kind'], 'cast_out');
    expect(castStream['token'], 'tok-abc');
  });
}
