package com.ecosystem.client

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

class Ed25519AuthTest {

    @Test
    fun ed25519SignVerifyAndSha256Fingerprint() {
        val seed = CryptoPrimitives.generateNonce()
        val pubBytes = CryptoPrimitives.ed25519PublicFromSeed(seed)
        val pubB64 = CryptoPrimitives.encodeBase64(pubBytes)
        val fp = CryptoPrimitives.sha256Fingerprint(pubBytes)

        assertEquals(16, fp.length)
        assertTrue(fp.all { it in '0'..'9' || it in 'a'..'f' })

        val msg = CryptoPrimitives.generateNonce()
        val sig = CryptoPrimitives.ed25519Sign(seed, msg)
        assertTrue(CryptoPrimitives.ed25519Verify(pubB64, msg, sig))
        assertFalse(CryptoPrimitives.ed25519Verify(pubB64, "tampered".toByteArray(), sig))
    }

    @Test
    fun x25519HkdfChaCha20Poly1305ChannelAndReplayRejection() {
        val srvEph = EphemeralKeypairKt.generate()
        val cliEph = EphemeralKeypairKt.generate()
        val srvEdPub = CryptoPrimitives.ed25519PublicFromSeed(CryptoPrimitives.generateNonce())
        val srvNonce = CryptoPrimitives.generateNonce()
        val cliNonce = CryptoPrimitives.generateNonce()

        val srvCh = srvEph.deriveChannel(true, "tv-1", srvEdPub, srvNonce, cliNonce, cliEph.publicBytes)
        val cliCh = cliEph.deriveChannel(false, "tv-1", srvEdPub, srvNonce, cliNonce, srvEph.publicBytes)

        assertArrayEquals(srvCh.channelBinding, cliCh.channelBinding)

        val (c0, ct0) = cliCh.encryptText("secret-pin-482910")
        assertEquals(0L, c0)
        assertEquals("secret-pin-482910", srvCh.decryptText(c0, ct0))

        // Replay of counter 0 must throw
        try {
            srvCh.decryptText(c0, ct0)
            fail("Expected replay rejection")
        } catch (_: SecurityException) {
        }

        // Reverse direction works
        val (s0, sct0) = srvCh.encryptText("session-token-ok")
        assertEquals("session-token-ok", cliCh.decryptText(s0, sct0))
    }

    @Test
    fun pairingWindowOffByDefaultLockoutAndRevocation() {
        var fakeNow = 100_000L
        val policy = PairingPolicyEngine(clockMs = { fakeNow })

        val clientSeed = CryptoPrimitives.generateNonce()
        val clientPub = CryptoPrimitives.encodeBase64(CryptoPrimitives.ed25519PublicFromSeed(clientSeed))
        val binding = CryptoPrimitives.generateNonce()
        val sig = CryptoPrimitives.ed25519Sign(clientSeed, binding)

        // Pairing is closed by default
        assertFalse(policy.isPairingOpen())
        assertNull(policy.currentPinOrNull())
        val closedErr = policy.verifyAndPair("123456", "phone-1", clientPub, sig, binding)
        assertTrue(closedErr!!.contains("Pairing mode is closed"))

        // Open 2-minute window
        val pin = policy.enablePairingMode(120_000L)
        assertTrue(policy.isPairingOpen())
        assertEquals(pin, policy.currentPinOrNull())

        // 5 bad PINs trigger lockout + rotation
        val badPin = if (pin == "000000") "111111" else "000000"
        for (i in 1..PairingPolicyEngine.MAX_PIN_ATTEMPTS) {
            val err = policy.verifyAndPair(badPin, "phone-1", clientPub, sig, binding)
            assertNotNull(err)
            if (i == PairingPolicyEngine.MAX_PIN_ATTEMPTS) {
                assertTrue(err!!.contains("Too many failed PIN attempts"))
            }
        }

        // Cooldown blocks even with rotated PIN
        val rotated = policy.currentPinOrNull()!!
        val cdErr = policy.verifyAndPair(rotated, "phone-1", clientPub, sig, binding)
        assertTrue(cdErr!!.contains("retry in"))

        // Advance past cooldown -> pairing succeeds and closes window
        fakeNow += PairingPolicyEngine.PIN_COOLDOWN_MS + 1_000L
        val ok = policy.verifyAndPair(rotated, "phone-1", clientPub, sig, binding)
        assertNull(ok)
        assertTrue(policy.isTrusted("phone-1"))
        assertFalse(policy.isPairingOpen())

        // Issue session token, then revoke peer -> both trust and token immediately invalidated
        val token = policy.issueSessionToken("phone-1")
        assertEquals("phone-1", policy.validateSessionToken(token))
        assertTrue(policy.revokePeer("phone-1"))
        assertFalse(policy.isTrusted("phone-1"))
        assertNull(policy.validateSessionToken(token))
    }
}
