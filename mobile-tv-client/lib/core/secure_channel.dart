import 'dart:convert';
import 'dart:math';
import 'dart:typed_data';
import 'package:cryptography/cryptography.dart';

/// Byte-exact Dart implementation of Ecosystem v2 Mutual Ed25519 + X25519 + HKDF-SHA256
/// + ChaCha20-Poly1305 AEAD transport matching `secure_channel.rs` and `Ed25519Auth.kt`.
class SecureChannelDart {
  static final _x25519 = X25519();
  static final _ed25519 = Ed25519();
  static final _sha256 = Sha256();
  static final _aead = Chacha20.poly1305Aead();
  static final _hkdf = Hkdf(hmac: Hmac.sha256(), outputLength: 32);
  static final _rng = Random.secure();

  final SecretKey _sendKey;
  final SecretKey _recvKey;
  final Uint8List channelBinding;

  int _sendCounter = 0;
  int _recvCounter = 0;

  SecureChannelDart._(this._sendKey, this._recvKey, this.channelBinding);

  static Uint8List generateRandomBytes(int length) {
    final out = Uint8List(length);
    for (var i = 0; i < length; i++) {
      out[i] = _rng.nextInt(256);
    }
    return out;
  }

  static Uint8List serverHandshakeTranscript(
    String serverDeviceId,
    List<int> serverNonce,
    List<int> serverEphemeralPub,
  ) {
    final builder = BytesBuilder(copy: false)
      ..add(utf8.encode('ecosystem-v2-srv|'))
      ..add(utf8.encode(serverDeviceId))
      ..addByte(0x7C) // '|'
      ..add(serverNonce)
      ..add(serverEphemeralPub);
    return builder.toBytes();
  }

  static Future<Uint8List> computeChannelBinding({
    required String serverDeviceId,
    required List<int> serverEd25519Pub,
    required List<int> serverNonce,
    required List<int> clientNonce,
    required List<int> serverX25519Pub,
    required List<int> clientX25519Pub,
  }) async {
    final builder = BytesBuilder(copy: false)
      ..add(utf8.encode('ecosystem-v2-bind|'))
      ..add(utf8.encode(serverDeviceId))
      ..addByte(0x7C)
      ..add(serverEd25519Pub)
      ..add(serverNonce)
      ..add(clientNonce)
      ..add(serverX25519Pub)
      ..add(clientX25519Pub);
    final hash = await _sha256.hash(builder.toBytes());
    return Uint8List.fromList(hash.bytes);
  }

  static Future<String> sha256Fingerprint(List<int> pubKeyBytes) async {
    final hash = await _sha256.hash(pubKeyBytes);
    return hash.bytes
        .take(8)
        .map((b) => b.toRadixString(16).padLeft(2, '0'))
        .join();
  }

  static Future<bool> verifyServerHandshake({
    required String serverDeviceId,
    required String serverPubKeyB64,
    required List<int> serverNonce,
    required List<int> serverEphemeralPub,
    required String serverSignatureB64,
  }) async {
    try {
      final pubBytes = base64Decode(serverPubKeyB64);
      final sigBytes = base64Decode(serverSignatureB64);
      if (pubBytes.length != 32 || sigBytes.length != 64) return false;
      final transcript = serverHandshakeTranscript(
        serverDeviceId,
        serverNonce,
        serverEphemeralPub,
      );
      final pubKey = SimplePublicKey(pubBytes, type: KeyPairType.ed25519);
      return await _ed25519.verify(
        transcript,
        signature: Signature(sigBytes, publicKey: pubKey),
      );
    } catch (_) {
      return false;
    }
  }

  /// Generates a client ephemeral X25519 keypair + client nonce, derives directional AEAD keys
  /// and returns `(channel, clientEphemeralPubB64, clientNonceB64)`.
  static Future<(SecureChannelDart, String, String)> establishClientChannel({
    required String serverDeviceId,
    required List<int> serverEd25519Pub,
    required List<int> serverNonce,
    required List<int> serverX25519Pub,
  }) async {
    final cliKeyPair = await _x25519.newKeyPair();
    final cliPub = await cliKeyPair.extractPublicKey();
    final cliNonce = generateRandomBytes(32);

    final sharedSecret = await _x25519.sharedSecretKey(
      keyPair: cliKeyPair,
      remotePublicKey: SimplePublicKey(serverX25519Pub, type: KeyPairType.x25519),
    );
    final sharedBytes = await sharedSecret.extractBytes();
    if (sharedBytes.every((b) => b == 0)) {
      throw StateError('Rejected low-order X25519 ephemeral key');
    }

    final salt = Uint8List(64)
      ..setRange(0, 32, serverNonce)
      ..setRange(32, 64, cliNonce);

    final c2sInfo = (BytesBuilder(copy: false)
          ..add(utf8.encode('ecosystem-v2-c2s|'))
          ..add(serverX25519Pub)
          ..add(cliPub.bytes))
        .toBytes();
    final s2cInfo = (BytesBuilder(copy: false)
          ..add(utf8.encode('ecosystem-v2-s2c|'))
          ..add(serverX25519Pub)
          ..add(cliPub.bytes))
        .toBytes();

    final c2sKey = await _hkdf.deriveKey(
      secretKey: sharedSecret,
      nonce: salt,
      info: c2sInfo,
    );
    final s2cKey = await _hkdf.deriveKey(
      secretKey: sharedSecret,
      nonce: salt,
      info: s2cInfo,
    );

    final binding = await computeChannelBinding(
      serverDeviceId: serverDeviceId,
      serverEd25519Pub: serverEd25519Pub,
      serverNonce: serverNonce,
      clientNonce: cliNonce,
      serverX25519Pub: serverX25519Pub,
      clientX25519Pub: cliPub.bytes,
    );

    return (
      SecureChannelDart._(c2sKey, s2cKey, binding),
      base64Encode(cliPub.bytes),
      base64Encode(cliNonce),
    );
  }

  /// Test helper: derives the matching server-side channel for unit testing roundtrips.
  static Future<SecureChannelDart> establishServerChannelForTest({
    required SimpleKeyPair serverKeyPair,
    required String serverDeviceId,
    required List<int> serverEd25519Pub,
    required List<int> serverNonce,
    required List<int> clientNonce,
    required List<int> clientX25519Pub,
  }) async {
    final srvPub = await serverKeyPair.extractPublicKey();
    final sharedSecret = await _x25519.sharedSecretKey(
      keyPair: serverKeyPair,
      remotePublicKey: SimplePublicKey(clientX25519Pub, type: KeyPairType.x25519),
    );
    final salt = Uint8List(64)
      ..setRange(0, 32, serverNonce)
      ..setRange(32, 64, clientNonce);
    final c2sInfo = (BytesBuilder(copy: false)
          ..add(utf8.encode('ecosystem-v2-c2s|'))
          ..add(srvPub.bytes)
          ..add(clientX25519Pub))
        .toBytes();
    final s2cInfo = (BytesBuilder(copy: false)
          ..add(utf8.encode('ecosystem-v2-s2c|'))
          ..add(srvPub.bytes)
          ..add(clientX25519Pub))
        .toBytes();
    final c2sKey = await _hkdf.deriveKey(secretKey: sharedSecret, nonce: salt, info: c2sInfo);
    final s2cKey = await _hkdf.deriveKey(secretKey: sharedSecret, nonce: salt, info: s2cInfo);
    final binding = await computeChannelBinding(
      serverDeviceId: serverDeviceId,
      serverEd25519Pub: serverEd25519Pub,
      serverNonce: serverNonce,
      clientNonce: clientNonce,
      serverX25519Pub: srvPub.bytes,
      clientX25519Pub: clientX25519Pub,
    );
    return SecureChannelDart._(s2cKey, c2sKey, binding);
  }

  static Uint8List _buildNonce(int counter) {
    final bd = ByteData(12);
    bd.setUint32(0, 0, Endian.little);
    bd.setUint64(4, counter, Endian.little);
    return bd.buffer.asUint8List();
  }

  static Uint8List _buildAad(int counter) {
    final out = Uint8List(27);
    final prefix = utf8.encode('ecosystem-v2-frame|');
    out.setRange(0, 19, prefix);
    final bd = ByteData.sublistView(out, 19, 27);
    bd.setUint64(0, counter, Endian.little);
    return out;
  }

  Future<(int, String)> encryptText(String plaintext) async {
    final counter = _sendCounter++;
    final box = await _aead.encrypt(
      utf8.encode(plaintext),
      secretKey: _sendKey,
      nonce: _buildNonce(counter),
      aad: _buildAad(counter),
    );
    final combined = Uint8List(box.cipherText.length + box.mac.bytes.length)
      ..setRange(0, box.cipherText.length, box.cipherText)
      ..setRange(box.cipherText.length, box.cipherText.length + box.mac.bytes.length, box.mac.bytes);
    return (counter, base64Encode(combined));
  }

  Future<String> decryptText(int counter, String ciphertextB64) async {
    if (counter != _recvCounter) {
      throw StateError('AEAD counter mismatch (expected $_recvCounter, got $counter)');
    }
    final raw = base64Decode(ciphertextB64);
    if (raw.length < 16) {
      throw StateError('Ciphertext too short');
    }
    final ct = raw.sublist(0, raw.length - 16);
    final mac = Mac(raw.sublist(raw.length - 16));
    final pt = await _aead.decrypt(
      SecretBox(ct, nonce: _buildNonce(counter), mac: mac),
      secretKey: _recvKey,
      aad: _buildAad(counter),
    );
    _recvCounter++;
    return utf8.decode(pt);
  }
}
