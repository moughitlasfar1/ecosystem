import 'dart:convert';
import 'package:cryptography/cryptography.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:uuid/uuid.dart';

/// Manages the local Ed25519 identity keypair and trusted paired peer keys/fingerprints
/// in secure storage so already-paired devices are recognized and auto-linked across IP changes.
class PairingService {
  static const _storage = FlutterSecureStorage();
  static const _deviceIdKey = 'ecosystem_device_id';
  static const _privateSeedKey = 'ecosystem_ed25519_seed';
  static const _trustedPeersKey = 'ecosystem_trusted_peers';
  static const _trustedFingerprintsKey = 'ecosystem_trusted_fingerprints';

  final Ed25519 _ed25519 = Ed25519();

  Future<String> getOrCreateDeviceId(String prefix) async {
    final existing = await _storage.read(key: _deviceIdKey);
    if (existing != null && existing.isNotEmpty) return existing;
    final generated = '$prefix-${const Uuid().v4()}';
    await _storage.write(key: _deviceIdKey, value: generated);
    return generated;
  }

  Future<String> getOrCreatePublicKeyBase64() async {
    final existingSeed = await _storage.read(key: _privateSeedKey);
    SimpleKeyPair keyPair;
    if (existingSeed != null) {
      keyPair = await _ed25519.newKeyPairFromSeed(base64Decode(existingSeed));
    } else {
      keyPair = await _ed25519.newKeyPair();
      final seed = await keyPair.extractPrivateKeyBytes();
      await _storage.write(key: _privateSeedKey, value: base64Encode(seed));
    }
    final publicKey = await keyPair.extractPublicKey();
    return base64Encode(publicKey.bytes);
  }

  Future<void> saveTrustedPeer(
    String peerDeviceId,
    String peerPublicKey, {
    String? fingerprint,
  }) async {
    final raw = await _storage.read(key: _trustedPeersKey);
    final Map<String, dynamic> map =
        raw != null ? jsonDecode(raw) as Map<String, dynamic> : {};
    map[peerDeviceId] = peerPublicKey;
    await _storage.write(key: _trustedPeersKey, value: jsonEncode(map));

    final fp = fingerprint ??
        (peerPublicKey.length >= 12
            ? peerPublicKey.substring(0, 12)
            : peerPublicKey);
    if (fp.isNotEmpty) {
      final rawFp = await _storage.read(key: _trustedFingerprintsKey);
      final Map<String, dynamic> fpMap =
          rawFp != null ? jsonDecode(rawFp) as Map<String, dynamic> : {};
      fpMap[fp] = peerDeviceId;
      await _storage.write(key: _trustedFingerprintsKey, value: jsonEncode(fpMap));
    }
  }

  Future<Set<String>> listTrustedDeviceIds() async {
    final raw = await _storage.read(key: _trustedPeersKey);
    if (raw == null) return {};
    final map = jsonDecode(raw) as Map<String, dynamic>;
    return map.keys.toSet();
  }

  Future<Set<String>> listTrustedFingerprints() async {
    final raw = await _storage.read(key: _trustedFingerprintsKey);
    if (raw == null) return {};
    final map = jsonDecode(raw) as Map<String, dynamic>;
    return map.keys.toSet();
  }

  Future<bool> isPeerTrusted(String peerDeviceId, {String? fingerprint}) async {
    final ids = await listTrustedDeviceIds();
    if (ids.contains(peerDeviceId)) return true;
    if (fingerprint != null && fingerprint.isNotEmpty && fingerprint != 'manual') {
      final fps = await listTrustedFingerprints();
      if (fps.contains(fingerprint)) return true;
    }
    return false;
  }
}
