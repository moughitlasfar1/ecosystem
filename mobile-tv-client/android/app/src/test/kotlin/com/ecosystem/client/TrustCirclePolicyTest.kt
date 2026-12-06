package com.ecosystem.client

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.security.SecureRandom

class TrustCirclePolicyTest {

    private fun randomSeed(): ByteArray = ByteArray(32).also { SecureRandom().nextBytes(it) }

    private fun issueCert(
        rootSeed: ByteArray,
        circleId: String,
        deviceId: String,
        deviceType: String,
        devicePub: String,
        serial: Long,
        issuedAt: Long = 1_000_000L,
        expiresAt: Long = 2_000_000_000_000L
    ): DeviceCert {
        val rootPub = CryptoPrimitives.encodeBase64(CryptoPrimitives.ed25519PublicFromSeed(rootSeed))
        val unsigned = DeviceCert(
            circleId = circleId,
            circlePubkey = rootPub,
            deviceId = deviceId,
            deviceName = deviceId,
            deviceType = deviceType,
            devicePubkey = devicePub,
            issuedAt = issuedAt,
            expiresAt = expiresAt,
            serial = serial,
            signature = ""
        )
        val sig = CryptoPrimitives.ed25519Sign(rootSeed, unsigned.canonicalPayload())
        return unsigned.copy(signature = sig)
    }

    private fun buildSync(
        rootSeed: ByteArray,
        circleId: String,
        certs: List<DeviceCert>,
        crlVersion: Long,
        revoked: List<String>
    ): TrustCircleSyncData {
        val rootPub = CryptoPrimitives.encodeBase64(CryptoPrimitives.ed25519PublicFromSeed(rootSeed))
        val crlSig = CryptoPrimitives.ed25519Sign(
            rootSeed,
            TrustCircleSyncData.canonicalCrlPayload(circleId, crlVersion, revoked)
        )
        return TrustCircleSyncData(
            circleId = circleId,
            circlePubkey = rootPub,
            certificates = certs,
            crlVersion = crlVersion,
            revokedDeviceIds = revoked,
            crlSignature = crlSig
        )
    }

    @Test
    fun syncPinsRootBlocksRollbackAndAuthenticatesCircleMembersWithoutPairwisePin() {
        var now = 10_000_000L
        val policy = TrustCirclePolicy { now }

        val rootSeed = randomSeed()
        val circleId = "circle-test1234"
        val tvSeed = randomSeed()
        val tvPub = CryptoPrimitives.encodeBase64(CryptoPrimitives.ed25519PublicFromSeed(tvSeed))
        val phoneSeed = randomSeed()
        val phonePub = CryptoPrimitives.encodeBase64(CryptoPrimitives.ed25519PublicFromSeed(phoneSeed))

        val tvCert = issueCert(rootSeed, circleId, "tv-1", "tv", tvPub, serial = 1)
        val phoneCert = issueCert(rootSeed, circleId, "phone-1", "phone", phonePub, serial = 2)

        val sync1 = buildSync(rootSeed, circleId, listOf(tvCert, phoneCert), crlVersion = 1, revoked = emptyList())
        assertTrue(policy.applySync(sync1).isSuccess)
        assertNotNull(policy.certificateFor("tv-1"))
        assertTrue(policy.verifyServerCertificate("tv-1", tvPub, tvCert))

        // Unpaired circle peer authenticates against TV using its root-signed cert + channel_binding sig
        val channelBinding = CryptoPrimitives.generateNonce()
        val peerSig = CryptoPrimitives.ed25519Sign(phoneSeed, channelBinding)
        assertNotNull(policy.verifyPeerCertificateAndSignature("phone-1", channelBinding, peerSig, phoneCert))

        // Tampered cert pubkey or wrong root is rejected
        val forgedSeed = randomSeed()
        val forgedCert = issueCert(forgedSeed, circleId, "evil-1", "phone", phonePub, serial = 9)
        assertNull(policy.verifyPeerCertificateAndSignature("evil-1", channelBinding, peerSig, forgedCert))

        // Different root sync after pinning MUST be rejected
        val rogueSync = buildSync(forgedSeed, circleId, emptyList(), crlVersion = 99, revoked = emptyList())
        assertTrue(policy.applySync(rogueSync).isFailure)

        // Revoking phone-1 increments CRL v2 and blocks subsequent certificate authentication
        val sync2 = buildSync(rootSeed, circleId, listOf(tvCert), crlVersion = 2, revoked = listOf("phone-1"))
        val revRes = policy.applySync(sync2)
        assertTrue(revRes.isSuccess)
        assertTrue(policy.isRevoked("phone-1"))
        assertNull(policy.verifyPeerCertificateAndSignature("phone-1", channelBinding, peerSig, phoneCert))

        // Anti-rollback: replaying CRL v1 after v2 MUST fail
        assertTrue(policy.applySync(sync1).isFailure)
        assertFalse(policy.verifyCertificate(phoneCert))

        // Expired TV cert fails verification
        now = tvCert.expiresAt + 1L
        assertFalse(policy.verifyServerCertificate("tv-1", tvPub, tvCert))
    }
}
