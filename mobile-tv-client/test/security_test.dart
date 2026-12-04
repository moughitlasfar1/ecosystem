import 'dart:convert';
import 'package:cryptography/cryptography.dart';
import 'package:ecosystem_mobile_tv_client/core/protocol.dart';
import 'package:ecosystem_mobile_tv_client/core/secure_channel.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  test('Server handshake Ed25519 signature verifies and rejects tampering', () async {
    final ed = Ed25519();
    final srvKeyPair = await ed.newKeyPair();
    final srvPub = await srvKeyPair.extractPublicKey();
    final srvPubB64 = base64Encode(srvPub.bytes);

    final srvNonce = SecureChannelDart.generateRandomBytes(32);
    final srvEph = SecureChannelDart.generateRandomBytes(32);
    final transcript = SecureChannelDart.serverHandshakeTranscript('pc-1', srvNonce, srvEph);
    final sig = await ed.sign(transcript, keyPair: srvKeyPair);
    final sigB64 = base64Encode(sig.bytes);

    expect(
      await SecureChannelDart.verifyServerHandshake(
        serverDeviceId: 'pc-1',
        serverPubKeyB64: srvPubB64,
        serverNonce: srvNonce,
        serverEphemeralPub: srvEph,
        serverSignatureB64: sigB64,
      ),
      isTrue,
    );

    // Wrong server ID must fail mutual-auth verification
    expect(
      await SecureChannelDart.verifyServerHandshake(
        serverDeviceId: 'pc-spoofed',
        serverPubKeyB64: srvPubB64,
        serverNonce: srvNonce,
        serverEphemeralPub: srvEph,
        serverSignatureB64: sigB64,
      ),
      isFalse,
    );
  });

  test('X25519 + HKDF-SHA256 + ChaCha20-Poly1305 roundtrip, replay and tamper rejection', () async {
    final x25519 = X25519();
    final srvEphKp = await x25519.newKeyPair();
    final srvEphPub = await srvEphKp.extractPublicKey();
    final srvEdPub = SecureChannelDart.generateRandomBytes(32);
    final srvNonce = SecureChannelDart.generateRandomBytes(32);

    final (cliCh, cliEphB64, cliNonceB64) = await SecureChannelDart.establishClientChannel(
      serverDeviceId: 'pc-1',
      serverEd25519Pub: srvEdPub,
      serverNonce: srvNonce,
      serverX25519Pub: srvEphPub.bytes,
    );

    final srvCh = await SecureChannelDart.establishServerChannelForTest(
      serverKeyPair: srvEphKp,
      serverDeviceId: 'pc-1',
      serverEd25519Pub: srvEdPub,
      serverNonce: srvNonce,
      clientNonce: base64Decode(cliNonceB64),
      clientX25519Pub: base64Decode(cliEphB64),
    );

    expect(cliCh.channelBinding, equals(srvCh.channelBinding));

    final (c0, ct0) = await cliCh.encryptText('secret pin 482910');
    expect(c0, 0);
    expect(await srvCh.decryptText(c0, ct0), 'secret pin 482910');

    // Replay of counter 0 must throw
    await expectLater(() => srvCh.decryptText(c0, ct0), throwsStateError);

    // Tampered ciphertext must fail Poly1305 authentication
    final (c1, ct1) = await cliCh.encryptText('clipboard payload');
    final bytes = base64Decode(ct1);
    bytes[0] ^= 0xFF;
    await expectLater(
      () => srvCh.decryptText(c1, base64Encode(bytes)),
      throwsA(isA<SecretBoxAuthenticationError>()),
    );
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
}
