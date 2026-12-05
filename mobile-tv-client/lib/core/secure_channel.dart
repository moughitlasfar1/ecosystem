import 'dart:convert';
import 'dart:math';
import 'dart:typed_data';
import 'package:cryptography/cryptography.dart';
import 'protocol.dart';

/// Byte-exact Dart implementation of Ecosystem v2/v1.1 Mutual Ed25519 + X25519 + HKDF-SHA256
/// + ChaCha20-Poly1305 AEAD transport matching `secure_channel.rs`, `Ed25519Auth.kt`, and `secure_channel_py.py`.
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

  String get authCode => shortAuthCode(channelBinding);

  static Uint8List generateRandomBytes(int length) {
    final out = Uint8List(length);
    for (var i = 0; i < length; i++) {
      out[i] = _rng.nextInt(256);
    }
    return out;
  }

  static Future<Uint8List> helloCapsHash(
    ProtocolVersion proto,
    List<String> caps,
  ) async {
    final canonical = canonicalHelloJson(proto, caps);
    final hash = await _sha256.hash(utf8.encode(canonical));
    return Uint8List.fromList(hash.bytes);
  }

  static String shortAuthCode(Uint8List channelBinding) {
    final bd = ByteData.sublistView(channelBinding, 0, 4);
    final val = bd.getUint32(0, Endian.big) % 1000000;
    return val.toString().padLeft(6, '0');
  }

  static Uint8List serverHandshakeTranscript(
    String serverDeviceId,
    List<int> serverNonce,
    List<int> serverEphemeralPub, {
    List<int>? serverHelloHash,
  }) {
    final builder = BytesBuilder(copy: false)
      ..add(utf8.encode('ecosystem-v2-srv|'))
      ..add(utf8.encode(serverDeviceId))
      ..addByte(0x7C) // '|'
      ..add(serverNonce)
      ..add(serverEphemeralPub);
    if (serverHelloHash != null) {
      builder.add(serverHelloHash);
    }
    return builder.toBytes();
  }

  static Future<Uint8List> computeChannelBinding({
    required String serverDeviceId,
    required List<int> serverEd25519Pub,
    required List<int> serverNonce,
    required List<int> clientNonce,
    required List<int> serverX25519Pub,
    required List<int> clientX25519Pub,
    List<int>? serverHelloHash,
    List<int>? clientHelloHash,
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
    if (serverHelloHash != null && clientHelloHash != null) {
      builder.add(serverHelloHash);
      builder.add(clientHelloHash);
    }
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
    List<int>? serverHelloHash,
  }) async {
    try {
      final pubBytes = base64Decode(serverPubKeyB64);
      final sigBytes = base64Decode(serverSignatureB64);
      if (pubBytes.length != 32 || sigBytes.length != 64) return false;
      final transcript = serverHandshakeTranscript(
        serverDeviceId,
        serverNonce,
        serverEphemeralPub,
        serverHelloHash: serverHelloHash,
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
    List<int>? serverHelloHash,
    List<int>? clientHelloHash,
  }) async {
    final cliKeyPair = await _x25519.newKeyPair();
    final cliNonce = generateRandomBytes(32);
    final cliPub = await cliKeyPair.extractPublicKey();

    final ch = await deriveChannelFromKeyPair(
      isServer: false,
      myKeyPair: cliKeyPair,
      peerX25519Pub: serverX25519Pub,
      serverDeviceId: serverDeviceId,
      serverEd25519Pub: serverEd25519Pub,
      serverNonce: serverNonce,
      clientNonce: cliNonce,
      serverHelloHash: serverHelloHash,
      clientHelloHash: clientHelloHash,
    );

    return (ch, base64Encode(cliPub.bytes), base64Encode(cliNonce));
  }

  /// Deterministic derivation helper (used by both production and shared vector tests).
  static Future<SecureChannelDart> deriveChannelFromKeyPair({
    required bool isServer,
    required SimpleKeyPair myKeyPair,
    required List<int> peerX25519Pub,
    required String serverDeviceId,
    required List<int> serverEd25519Pub,
    required List<int> serverNonce,
    required List<int> clientNonce,
    List<int>? serverHelloHash,
    List<int>? clientHelloHash,
  }) async {
    final myPub = await myKeyPair.extractPublicKey();
    final sharedSecret = await _x25519.sharedSecretKey(
      keyPair: myKeyPair,
      remotePublicKey: SimplePublicKey(peerX25519Pub, type: KeyPairType.x25519),
    );
    final sharedBytes = await sharedSecret.extractBytes();
    if (sharedBytes.every((b) => b == 0)) {
      throw StateError('Rejected low-order X25519 ephemeral key');
    }

    final srvPub = isServer ? myPub.bytes : peerX25519Pub;
    final cliPub = isServer ? peerX25519Pub : myPub.bytes;

    final salt = Uint8List(64)
      ..setRange(0, 32, serverNonce)
      ..setRange(32, 64, clientNonce);

    final c2sInfo = (BytesBuilder(copy: false)
          ..add(utf8.encode('ecosystem-v2-c2s|'))
          ..add(srvPub)
          ..add(cliPub))
        .toBytes();
    final s2cInfo = (BytesBuilder(copy: false)
          ..add(utf8.encode('ecosystem-v2-s2c|'))
          ..add(srvPub)
          ..add(cliPub))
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
      clientNonce: clientNonce,
      serverX25519Pub: srvPub,
      clientX25519Pub: cliPub,
      serverHelloHash: serverHelloHash,
      clientHelloHash: clientHelloHash,
    );

    return SecureChannelDart._(
      isServer ? s2cKey : c2sKey,
      isServer ? c2sKey : s2cKey,
      binding,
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
    List<int>? serverHelloHash,
    List<int>? clientHelloHash,
  }) =>
      deriveChannelFromKeyPair(
        isServer: true,
        myKeyPair: serverKeyPair,
        peerX25519Pub: clientX25519Pub,
        serverDeviceId: serverDeviceId,
        serverEd25519Pub: serverEd25519Pub,
        serverNonce: serverNonce,
        clientNonce: clientNonce,
        serverHelloHash: serverHelloHash,
        clientHelloHash: clientHelloHash,
      );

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

  /// Raw binary AEAD seal (no base64 wrapper) for M2 encrypted bulk transfer chunks.
  Future<(int, Uint8List)> sealBytes(List<int> plaintext) async {
    final counter = _sendCounter++;
    final box = await _aead.encrypt(
      plaintext,
      secretKey: _sendKey,
      nonce: _buildNonce(counter),
      aad: _buildAad(counter),
    );
    final combined = Uint8List(box.cipherText.length + box.mac.bytes.length)
      ..setRange(0, box.cipherText.length, box.cipherText)
      ..setRange(
        box.cipherText.length,
        box.cipherText.length + box.mac.bytes.length,
        box.mac.bytes,
      );
    return (counter, combined);
  }

  /// Raw binary AEAD open enforcing strict monotonic counter and Poly1305 authentication.
  Future<Uint8List> openBytes(int counter, List<int> ciphertext) async {
    if (counter != _recvCounter) {
      throw StateError(
        'AEAD counter mismatch (expected $_recvCounter, got $counter)',
      );
    }
    if (ciphertext.length < 16) {
      throw StateError('Ciphertext too short');
    }
    final ct = ciphertext.sublist(0, ciphertext.length - 16);
    final mac = Mac(ciphertext.sublist(ciphertext.length - 16));
    final pt = await _aead.decrypt(
      SecretBox(ct, nonce: _buildNonce(counter), mac: mac),
      secretKey: _recvKey,
      aad: _buildAad(counter),
    );
    _recvCounter++;
    return Uint8List.fromList(pt);
  }

  Future<(int, String)> encryptText(String plaintext) async {
    final (counter, raw) = await sealBytes(utf8.encode(plaintext));
    return (counter, base64Encode(raw));
  }

  Future<String> decryptText(int counter, String ciphertextB64) async {
    final pt = await openBytes(counter, base64Decode(ciphertextB64));
    return utf8.decode(pt);
  }
}
