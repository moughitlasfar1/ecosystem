package com.ecosystem.client

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import java.io.File

class Ed25519AuthTest {

    private fun hexDecode(hex: String): ByteArray {
        val out = ByteArray(hex.length / 2)
        for (i in out.indices) {
            out[i] = hex.substring(i * 2, i * 2 + 2).toInt(16).toByte()
        }
        return out
    }

    private fun hexEncode(bytes: ByteArray): String =
        bytes.joinToString("") { "%02x".format(it) }

    /** Minimal pure-JVM JSON parser so unit tests never hit Android's stubbed org.json.JSONObject. */
    private class MiniJson(private val s: String) {
        private var i = 0
        private fun skipWs() {
            while (i < s.length && s[i].isWhitespace()) i++
        }
        fun parse(): Any? {
            skipWs()
            return when (s[i]) {
                '{' -> parseObj()
                '[' -> parseArr()
                '"' -> parseStr()
                't', 'f' -> parseBool()
                'n' -> { i += 4; null }
                else -> parseNum()
            }
        }
        private fun parseObj(): Map<String, Any?> {
            i++ // '{'
            val map = LinkedHashMap<String, Any?>()
            skipWs()
            if (s[i] == '}') { i++; return map }
            while (true) {
                skipWs()
                val key = parseStr()
                skipWs()
                require(s[i++] == ':')
                map[key] = parse()
                skipWs()
                if (s[i] == ',') { i++; continue }
                require(s[i++] == '}')
                return map
            }
        }
        private fun parseArr(): List<Any?> {
            i++ // '['
            val list = ArrayList<Any?>()
            skipWs()
            if (s[i] == ']') { i++; return list }
            while (true) {
                list.add(parse())
                skipWs()
                if (s[i] == ',') { i++; continue }
                require(s[i++] == ']')
                return list
            }
        }
        private fun parseStr(): String {
            require(s[i++] == '"')
            val sb = StringBuilder()
            while (s[i] != '"') {
                val c = s[i++]
                if (c == '\\') {
                    val esc = s[i++]
                    sb.append(
                        when (esc) {
                            '"', '\\', '/' -> esc
                            'n' -> '\n'
                            'r' -> '\r'
                            't' -> '\t'
                            else -> esc
                        }
                    )
                } else {
                    sb.append(c)
                }
            }
            i++ // '"'
            return sb.toString()
        }
        private fun parseBool(): Boolean {
            return if (s.startsWith("true", i)) { i += 4; true } else { i += 5; false }
        }
        private fun parseNum(): Long {
            val start = i
            while (i < s.length && (s[i].isDigit() || s[i] == '-')) i++
            return s.substring(start, i).toLong()
        }
    }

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

    @Suppress("UNCHECKED_CAST")
    @Test
    fun reproducesSharedKnownAnswerVectorsByteForByte() {
        val candidates = listOf(
            File("../../../proto/test-vectors/secure_channel.json"),
            File("../../proto/test-vectors/secure_channel.json"),
            File("../proto/test-vectors/secure_channel.json")
        )
        val vecFile = candidates.firstOrNull { it.exists() }
            ?: error("Could not locate proto/test-vectors/secure_channel.json from ${File(".").absolutePath}")
        val v = MiniJson(vecFile.readText(Charsets.UTF_8)).parse() as Map<String, Any?>

        val serverId = v["server_device_id"] as String
        val srvEdPub = hexDecode(v["server_ed25519_pub_hex"] as String)
        val srvEdB64 = v["server_ed25519_pub_b64"] as String
        val srvXPriv = hexDecode(v["server_x25519_priv_hex"] as String)
        val cliXPriv = hexDecode(v["client_x25519_priv_hex"] as String)
        val srvNonce = hexDecode(v["server_nonce_hex"] as String)
        val cliNonce = hexDecode(v["client_nonce_hex"] as String)
        val srvCaps = (v["server_caps"] as List<String>)
        val cliCaps = (v["client_caps"] as List<String>)

        assertEquals(v["server_hello_canonical"] as String, CryptoPrimitives.canonicalHelloJson(1, 1, srvCaps))
        assertEquals(v["client_hello_canonical"] as String, CryptoPrimitives.canonicalHelloJson(1, 1, cliCaps))

        val sh = CryptoPrimitives.helloCapsHash(1, 1, srvCaps)
        val ch = CryptoPrimitives.helloCapsHash(1, 1, cliCaps)
        assertEquals(v["server_hello_hash_hex"] as String, hexEncode(sh))
        assertEquals(v["client_hello_hash_hex"] as String, hexEncode(ch))

        val srvEph = EphemeralKeypairKt.fromSecretBytes(srvXPriv)
        val cliEph = EphemeralKeypairKt.fromSecretBytes(cliXPriv)
        assertEquals(v["server_x25519_pub_hex"] as String, hexEncode(srvEph.publicBytes))
        assertEquals(v["client_x25519_pub_hex"] as String, hexEncode(cliEph.publicBytes))

        val transcript = CryptoPrimitives.serverHandshakeTranscript(serverId, srvNonce, srvEph.publicBytes, sh)
        assertEquals(v["server_transcript_v11_hex"] as String, hexEncode(transcript))
        assertTrue(CryptoPrimitives.ed25519Verify(srvEdB64, transcript, v["server_signature_v11_b64"] as String))

        val bindingV10 = CryptoPrimitives.computeChannelBinding(
            serverId, srvEdPub, srvNonce, cliNonce, srvEph.publicBytes, cliEph.publicBytes
        )
        assertEquals(v["channel_binding_v10_hex"] as String, hexEncode(bindingV10))
        assertEquals(v["short_auth_code_v10"] as String, CryptoPrimitives.shortAuthCode(bindingV10))

        val srvCh = srvEph.deriveChannel(true, serverId, srvEdPub, srvNonce, cliNonce, cliEph.publicBytes, sh, ch)
        val cliCh = cliEph.deriveChannel(false, serverId, srvEdPub, srvNonce, cliNonce, srvEph.publicBytes, sh, ch)
        assertEquals(v["channel_binding_v11_hex"] as String, hexEncode(cliCh.channelBinding))
        assertEquals(v["short_auth_code_v11"] as String, cliCh.authCode())

        val c2sFrames = v["c2s_frames"] as List<Map<String, Any?>>
        for (f in c2sFrames) {
            val pt = f["plaintext_utf8"] as String
            val (c, ctB64) = cliCh.encryptText(pt)
            assertEquals(f["counter"] as Long, c)
            assertEquals(f["ciphertext_b64"] as String, ctB64)
            assertEquals(pt, srvCh.decryptText(c, ctB64))
        }

        val s2cFrames = v["s2c_frames"] as List<Map<String, Any?>>
        val s0 = s2cFrames[0]
        val (sc0, sct0) = srvCh.encryptText(s0["plaintext_utf8"] as String)
        assertEquals(0L, sc0)
        assertEquals(s0["ciphertext_b64"] as String, sct0)
        assertEquals(s0["plaintext_utf8"] as String, cliCh.decryptText(sc0, sct0))

        val s1 = s2cFrames[1]
        val rawPt = hexDecode(s1["plaintext_hex"] as String)
        val (sc1, sct1) = srvCh.sealBytes(rawPt)
        assertEquals(1L, sc1)
        assertEquals(s1["ciphertext_hex"] as String, hexEncode(sct1))
        assertArrayEquals(rawPt, cliCh.openBytes(sc1, sct1))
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

        try {
            srvCh.decryptText(c0, ct0)
            fail("Expected replay rejection")
        } catch (_: SecurityException) {
        }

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

        assertFalse(policy.isPairingOpen())
        assertNull(policy.currentPinOrNull())
        val closedErr = policy.verifyAndPair("123456", "phone-1", clientPub, sig, binding)
        assertTrue(closedErr!!.contains("Pairing mode is closed"))

        val pin = policy.enablePairingMode(120_000L)
        assertTrue(policy.isPairingOpen())
        assertEquals(pin, policy.currentPinOrNull())

        val badPin = if (pin == "000000") "111111" else "000000"
        for (i in 1..PairingPolicyEngine.MAX_PIN_ATTEMPTS) {
            val err = policy.verifyAndPair(badPin, "phone-1", clientPub, sig, binding)
            assertNotNull(err)
            if (i == PairingPolicyEngine.MAX_PIN_ATTEMPTS) {
                assertTrue(err!!.contains("Too many failed PIN attempts"))
            }
        }

        val rotated = policy.currentPinOrNull()!!
        val cdErr = policy.verifyAndPair(rotated, "phone-1", clientPub, sig, binding)
        assertTrue(cdErr!!.contains("retry in"))

        fakeNow += PairingPolicyEngine.PIN_COOLDOWN_MS + 1_000L
        val ok = policy.verifyAndPair(rotated, "phone-1", clientPub, sig, binding)
        assertNull(ok)
        assertTrue(policy.isTrusted("phone-1"))
        assertFalse(policy.isPairingOpen())

        val token = policy.issueSessionToken("phone-1")
        assertEquals("phone-1", policy.validateSessionToken(token))
        assertTrue(policy.revokePeer("phone-1"))
        assertFalse(policy.isTrusted("phone-1"))
        assertNull(policy.validateSessionToken(token))
    }
}
