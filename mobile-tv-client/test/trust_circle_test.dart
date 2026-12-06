import 'dart:convert';
import 'package:cryptography/cryptography.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:ecosystem_mobile_tv_client/core/trust_circle.dart';

void main() {
  test('TrustCircleVerifier verifies signed certs/CRLs and blocks tampering or rollback', () async {
    final ed = Ed25519();
    final rootKp = await ed.newKeyPair();
    final rootPubB64 = base64Encode((await rootKp.extractPublicKey()).bytes);
    const circleId = 'circle-darttest1';

    Future<Map<String, dynamic>> signCert(
      String deviceId,
      String type,
      String pubB64,
      int serial,
    ) async {
      final map = <String, dynamic>{
        'circle_id': circleId,
        'circle_pubkey': rootPubB64,
        'device_id': deviceId,
        'device_name': deviceId,
        'device_type': type,
        'device_pubkey': pubB64,
        'issued_at': 1000,
        'expires_at': 2000000,
        'serial': serial,
      };
      final sig = await ed.sign(
        TrustCircleVerifier.canonicalCertPayload(map),
        keyPair: rootKp,
      );
      map['signature'] = base64Encode(sig.bytes);
      return map;
    }

    final certPhone = await signCert('phone-1', 'phone', 'P' * 44, 1);
    final certTv = await signCert('tv-1', 'tv', 'T' * 44, 2);

    final syncV1 = <String, dynamic>{
      'circle_id': circleId,
      'circle_pubkey': rootPubB64,
      'certificates': [certPhone, certTv],
      'crl_version': 1,
      'revoked_device_ids': <String>[],
    };
    final sig1 = await ed.sign(
      TrustCircleVerifier.canonicalCrlPayload(circleId, 1, const []),
      keyPair: rootKp,
    );
    syncV1['crl_signature'] = base64Encode(sig1.bytes);

    expect(
      await TrustCircleVerifier.verifySyncPayload(
        syncV1,
        expectedCirclePubkey: rootPubB64,
        minCrlVersion: 1,
        nowMs: 5000,
      ),
      isTrue,
    );

    // Expired cert rejected
    expect(
      await TrustCircleVerifier.verifyDeviceCertificate(
        certTv,
        expectedCirclePubkey: rootPubB64,
        revokedDeviceIds: const {},
        nowMs: 3000000,
      ),
      isFalse,
    );

    // Tampered pubkey rejected
    final tampered = Map<String, dynamic>.from(certPhone)..['device_pubkey'] = 'Z' * 44;
    expect(
      await TrustCircleVerifier.verifyDeviceCertificate(
        tampered,
        expectedCirclePubkey: rootPubB64,
        revokedDeviceIds: const {},
        nowMs: 5000,
      ),
      isFalse,
    );

    // Revoked CRL v2 validates, while rollback to v1 under minCrlVersion=2 fails
    final syncV2 = <String, dynamic>{
      'circle_id': circleId,
      'circle_pubkey': rootPubB64,
      'certificates': [certTv],
      'crl_version': 2,
      'revoked_device_ids': ['phone-1'],
    };
    final sig2 = await ed.sign(
      TrustCircleVerifier.canonicalCrlPayload(circleId, 2, const ['phone-1']),
      keyPair: rootKp,
    );
    syncV2['crl_signature'] = base64Encode(sig2.bytes);

    expect(
      await TrustCircleVerifier.verifySyncPayload(
        syncV2,
        expectedCirclePubkey: rootPubB64,
        minCrlVersion: 2,
        nowMs: 5000,
      ),
      isTrue,
    );
    expect(
      await TrustCircleVerifier.verifySyncPayload(
        syncV1,
        expectedCirclePubkey: rootPubB64,
        minCrlVersion: 2,
        nowMs: 5000,
      ),
      isFalse,
    );
  });
}
