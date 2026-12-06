import 'dart:convert';
import 'package:cryptography/cryptography.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:uuid/uuid.dart';

/// Manages the local Ed25519 identity keypair, challenge-response signing,
/// SHA-256 public-key fingerprints, and trusted paired peer keys in secure storage.
class PairingService {
  static const _storage = FlutterSecureStorage();
  static const _deviceIdKey = 'ecosystem_device_id';
  static const _privateSeedKey = 'ecosystem_ed25519_seed';
  static const _trustedPeersKey = 'ecosystem_trusted_peers';
  static const _trustedFingerprintsKey = 'ecosystem_trusted_fingerprints';

  final Ed25519 _ed25519 = Ed25519();
  final Sha256 _sha256 = Sha256();

  Future<String> getOrCreateDeviceId(String prefix) async {
    final existing = await _storage.read(key: _deviceIdKey);
    if (existing != null && existing.isNotEmpty) return existing;
    final generated = '$prefix-${const Uuid().v4()}';
    await _storage.write(key: _deviceIdKey, value: generated);
    return generated;
  }

  Future<SimpleKeyPair> _getOrCreateKeyPair() async {
    final existingSeed = await _storage.read(key: _privateSeedKey);
    if (existingSeed != null && existingSeed.isNotEmpty) {
      return _ed25519.newKeyPairFromSeed(base64Decode(existingSeed));
    }
    final keyPair = await _ed25519.newKeyPair();
    final seed = await keyPair.extractPrivateKeyBytes();
    await _storage.write(key: _privateSeedKey, value: base64Encode(seed));
    return keyPair;
  }

  Future<String> getOrCreatePrivateSeedBase64() async {
    final kp = await _getOrCreateKeyPair();
    final seed = await kp.extractPrivateKeyBytes();
    return base64Encode(seed);
  }

  Future<String> getOrCreatePublicKeyBase64() async {
    final keyPair = await _getOrCreateKeyPair();
    final publicKey = await keyPair.extractPublicKey();
    return base64Encode(publicKey.bytes);
  }

  /// Signs raw bytes (e.g., 32-byte channel_binding) with this device's Ed25519 private key.
  Future<String> signBytesBase64(List<int> messageBytes) async {
    final keyPair = await _getOrCreateKeyPair();
    final sig = await _ed25519.sign(messageBytes, keyPair: keyPair);
    return base64Encode(sig.bytes);
  }

  /// Signs a Base64-encoded challenge nonce with this device's Ed25519 key.
  Future<String> signNonceBase64(String nonceBase64) async {
    return signBytesBase64(base64Decode(nonceBase64));
  }

  Future<String?> getPinnedPeerPublicKey(String peerDeviceId) async {
    final raw = await _storage.read(key: _trustedPeersKey);
    if (raw == null) return null;
    final map = jsonDecode(raw) as Map<String, dynamic>;
    final key = map[peerDeviceId] as String?;
    return (key != null && key.isNotEmpty) ? key : null;
  }

  /// Computes the 16-hex-char SHA-256 fingerprint over a raw 32-byte Ed25519 public key.
  Future<String> fingerprintFromPublicKey(String publicKeyBase64) async {
    try {
      final raw = base64Decode(publicKeyBase64);
      if (raw.length != 32) return '';
      final hash = await _sha256.hash(raw);
      return hash.bytes
          .take(8)
          .map((b) => b.toRadixString(16).padLeft(2, '0'))
          .join();
    } catch (_) {
      return '';
    }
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

    final computedFp = await fingerprintFromPublicKey(peerPublicKey);
    final fp = (computedFp.isNotEmpty ? computedFp : fingerprint) ?? '';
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
    if (fingerprint != null &&
        fingerprint.isNotEmpty &&
        fingerprint != 'manual' &&
        fingerprint != 'saved') {
      final fps = await listTrustedFingerprints();
      if (fps.contains(fingerprint)) return true;
    }
    return false;
  }

  Future<void> revokeTrustedPeer(String peerDeviceId) async {
    final raw = await _storage.read(key: _trustedPeersKey);
    if (raw != null) {
      final map = jsonDecode(raw) as Map<String, dynamic>;
      if (map.remove(peerDeviceId) != null) {
        await _storage.write(key: _trustedPeersKey, value: jsonEncode(map));
      }
    }
    final rawFp = await _storage.read(key: _trustedFingerprintsKey);
    if (rawFp != null) {
      final fpMap = jsonDecode(rawFp) as Map<String, dynamic>;
      fpMap.removeWhere((_, v) => v == peerDeviceId);
      await _storage.write(key: _trustedFingerprintsKey, value: jsonEncode(fpMap));
    }
  }
}
