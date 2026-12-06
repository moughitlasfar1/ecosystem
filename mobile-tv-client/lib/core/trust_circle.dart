import 'dart:convert';
import 'package:cryptography/cryptography.dart';

/// Pure-Dart verifier for Ecosystem Trust Circle root-signed Ed25519 certificates
/// and monotonically versioned Certificate Revocation Lists (CRLs), matching
/// `trust_circle.rs` and `TrustCirclePolicy.kt` byte-for-byte.
class TrustCircleVerifier {
  static final _ed25519 = Ed25519();

  static List<int> canonicalCertPayload(Map<String, dynamic> cert) {
    final circleId = cert['circle_id']?.toString() ?? '';
    final deviceId = cert['device_id']?.toString() ?? '';
    final deviceType = cert['device_type']?.toString() ?? '';
    final devicePubkey = cert['device_pubkey']?.toString() ?? '';
    final issuedAt = (cert['issued_at'] as num?)?.toInt() ?? 0;
    final expiresAt = (cert['expires_at'] as num?)?.toInt() ?? 0;
    final serial = (cert['serial'] as num?)?.toInt() ?? 0;
    return utf8.encode(
      'ecosystem-cert-v1|$circleId|$deviceId|$deviceType|$devicePubkey|$issuedAt|$expiresAt|$serial',
    );
  }

  static List<int> canonicalCrlPayload(
    String circleId,
    int crlVersion,
    List<String> revokedIds,
  ) {
    final sorted = revokedIds.where((e) => e.isNotEmpty).toSet().toList()..sort();
    return utf8.encode('ecosystem-crl-v1|$circleId|$crlVersion|${sorted.join(',')}');
  }

  static Future<bool> verifyEd25519(
    String pubkeyB64,
    List<int> payload,
    String signatureB64,
  ) async {
    try {
      final pubBytes = base64Decode(pubkeyB64.trim());
      final sigBytes = base64Decode(signatureB64.trim());
      if (pubBytes.length != 32 || sigBytes.length != 64) return false;
      final pub = SimplePublicKey(pubBytes, type: KeyPairType.ed25519);
      return await _ed25519.verify(
        payload,
        signature: Signature(sigBytes, publicKey: pub),
      );
    } catch (_) {
      return false;
    }
  }

  static Future<bool> verifyDeviceCertificate(
    Map<String, dynamic> cert, {
    required String expectedCirclePubkey,
    required Set<String> revokedDeviceIds,
    int? nowMs,
  }) async {
    final circlePub = cert['circle_pubkey']?.toString() ?? '';
    final deviceId = cert['device_id']?.toString() ?? '';
    final signature = cert['signature']?.toString() ?? '';
    final expiresAt = (cert['expires_at'] as num?)?.toInt() ?? -1;
    if (circlePub != expectedCirclePubkey || deviceId.isEmpty || signature.isEmpty) {
      return false;
    }
    if (revokedDeviceIds.contains(deviceId)) return false;
    final now = nowMs ?? DateTime.now().millisecondsSinceEpoch;
    if (now > expiresAt) return false;
    return verifyEd25519(expectedCirclePubkey, canonicalCertPayload(cert), signature);
  }

  static Future<bool> verifySyncPayload(
    Map<String, dynamic> payload, {
    required String expectedCirclePubkey,
    required int minCrlVersion,
    int? nowMs,
  }) async {
    final circleId = payload['circle_id']?.toString() ?? '';
    final circlePub = payload['circle_pubkey']?.toString() ?? '';
    final crlVersion = (payload['crl_version'] as num?)?.toInt() ?? -1;
    final crlSig = payload['crl_signature']?.toString() ?? '';
    if (circleId.isEmpty || circlePub != expectedCirclePubkey || crlSig.isEmpty) {
      return false;
    }
    if (crlVersion < minCrlVersion) return false;

    final revoked = ((payload['revoked_device_ids'] as List?) ?? const [])
        .map((e) => e.toString())
        .toList();
    final crlOk = await verifyEd25519(
      expectedCirclePubkey,
      canonicalCrlPayload(circleId, crlVersion, revoked),
      crlSig,
    );
    if (!crlOk) return false;

    final revokedSet = revoked.toSet();
    final certs = (payload['certificates'] as List?) ?? const [];
    for (final rawCert in certs) {
      if (rawCert is! Map<String, dynamic>) return false;
      final ok = await verifyDeviceCertificate(
        rawCert,
        expectedCirclePubkey: expectedCirclePubkey,
        revokedDeviceIds: revokedSet,
        nowMs: nowMs,
      );
      if (!ok) return false;
    }
    return true;
  }
}
