package com.ecosystem.client

import android.content.Context
import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import org.bouncycastle.crypto.digests.SHA256Digest
import org.bouncycastle.crypto.generators.HKDFBytesGenerator
import org.bouncycastle.crypto.modes.ChaCha20Poly1305
import org.bouncycastle.crypto.params.AEADParameters
import org.bouncycastle.crypto.params.Ed25519PrivateKeyParameters
import org.bouncycastle.crypto.params.Ed25519PublicKeyParameters
import org.bouncycastle.crypto.params.HKDFParameters
import org.bouncycastle.crypto.params.KeyParameter
import org.bouncycastle.crypto.params.X25519PrivateKeyParameters
import org.bouncycastle.crypto.params.X25519PublicKeyParameters
import org.bouncycastle.crypto.signers.Ed25519Signer
import org.json.JSONObject
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.KeyStore
import java.security.MessageDigest
import java.security.SecureRandom
import java.util.Base64
import java.util.concurrent.ConcurrentHashMap
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * Pure-JVM RFC 8032 Ed25519 + RFC 7748 X25519 + RFC 5869 HKDF-SHA256 + RFC 8439 ChaCha20-Poly1305
 * matching `pc-client/src-tauri/src/secure_channel.rs` byte-for-byte.
 */
object CryptoPrimitives {
    private val rng = SecureRandom()

    fun generateNonce(): ByteArray = ByteArray(32).also { rng.nextBytes(it) }

    fun generateHexToken(numBytes: Int = 32): String {
        val bytes = ByteArray(numBytes)
        rng.nextBytes(bytes)
        return bytes.joinToString("") { "%02x".format(it) }
    }

    fun encodeBase64(bytes: ByteArray): String = Base64.getEncoder().encodeToString(bytes)

    fun decodeBase64(b64: String): ByteArray? = try {
        Base64.getDecoder().decode(b64.trim())
    } catch (_: Exception) {
        null
    }

    fun sha256Fingerprint(pubKeyBytes: ByteArray): String {
        val digest = MessageDigest.getInstance("SHA-256").digest(pubKeyBytes)
        return digest.take(8).joinToString("") { "%02x".format(it) }
    }

    fun constantTimeEquals(a: String, b: String): Boolean {
        return MessageDigest.isEqual(
            a.toByteArray(Charsets.UTF_8),
            b.toByteArray(Charsets.UTF_8)
        )
    }

    fun ed25519PublicFromSeed(seed: ByteArray): ByteArray {
        require(seed.size == 32) { "Ed25519 seed must be 32 bytes" }
        return Ed25519PrivateKeyParameters(seed, 0).generatePublicKey().encoded
    }

    fun ed25519Sign(seed: ByteArray, message: ByteArray): String {
        val priv = Ed25519PrivateKeyParameters(seed, 0)
        val signer = Ed25519Signer()
        signer.init(true, priv)
        signer.update(message, 0, message.size)
        return encodeBase64(signer.generateSignature())
    }

    fun ed25519Verify(publicKeyB64: String, message: ByteArray, signatureB64: String): Boolean {
        val pubBytes = decodeBase64(publicKeyB64) ?: return false
        val sigBytes = decodeBase64(signatureB64) ?: return false
        if (pubBytes.size != 32 || sigBytes.size != 64) return false
        return try {
            val pub = Ed25519PublicKeyParameters(pubBytes, 0)
            val verifier = Ed25519Signer()
            verifier.init(false, pub)
            verifier.update(message, 0, message.size)
            verifier.verifySignature(sigBytes)
        } catch (_: Exception) {
            false
        }
    }

    private fun jsonQuote(s: String): String {
        val sb = StringBuilder(s.length + 2)
        sb.append('"')
        for (c in s) {
            when (c) {
                '"' -> sb.append("\\\"")
                '\\' -> sb.append("\\\\")
                '\b' -> sb.append("\\b")
                '\u000C' -> sb.append("\\f")
                '\n' -> sb.append("\\n")
                '\r' -> sb.append("\\r")
                '\t' -> sb.append("\\t")
                else -> sb.append(c)
            }
        }
        sb.append('"')
        return sb.toString()
    }

    fun canonicalHelloJson(major: Int, minor: Int, caps: Collection<String>): String {
        val sorted = caps.toSortedSet()
        val capsJson = sorted.joinToString(",", "[", "]") { jsonQuote(it) }
        return "{\"caps\":$capsJson,\"proto\":{\"major\":$major,\"minor\":$minor}}"
    }

    fun helloCapsHash(major: Int, minor: Int, caps: Collection<String>): ByteArray {
        val canonical = canonicalHelloJson(major, minor, caps)
        return MessageDigest.getInstance("SHA-256").digest(canonical.toByteArray(Charsets.UTF_8))
    }

    fun intersectCaps(local: Collection<String>, remote: Collection<String>): List<String> {
        val remoteSet = remote.toSet()
        return local.filter { it in remoteSet }.toSortedSet().toList()
    }

    fun shortAuthCode(channelBinding: ByteArray): String {
        val v = ByteBuffer.wrap(channelBinding, 0, 4).order(ByteOrder.BIG_ENDIAN).int.toLong() and 0xFFFFFFFFL
        return "%06d".format(v % 1_000_000L)
    }

    fun serverHandshakeTranscript(
        serverDeviceId: String,
        serverNonce: ByteArray,
        serverEphemeralPub: ByteArray,
        serverHelloHash: ByteArray? = null
    ): ByteArray {
        val prefix = "ecosystem-v2-srv|".toByteArray(Charsets.UTF_8)
        val idBytes = serverDeviceId.toByteArray(Charsets.UTF_8)
        val extra = if (serverHelloHash != null) 32 else 0
        val out = ByteArray(prefix.size + idBytes.size + 1 + 32 + 32 + extra)
        var off = 0
        System.arraycopy(prefix, 0, out, off, prefix.size); off += prefix.size
        System.arraycopy(idBytes, 0, out, off, idBytes.size); off += idBytes.size
        out[off++] = '|'.code.toByte()
        System.arraycopy(serverNonce, 0, out, off, 32); off += 32
        System.arraycopy(serverEphemeralPub, 0, out, off, 32); off += 32
        if (serverHelloHash != null) {
            System.arraycopy(serverHelloHash, 0, out, off, 32)
        }
        return out
    }

    fun computeChannelBinding(
        serverDeviceId: String,
        serverEd25519Pub: ByteArray,
        serverNonce: ByteArray,
        clientNonce: ByteArray,
        serverX25519Pub: ByteArray,
        clientX25519Pub: ByteArray,
        serverHelloHash: ByteArray? = null,
        clientHelloHash: ByteArray? = null
    ): ByteArray {
        val md = MessageDigest.getInstance("SHA-256")
        md.update("ecosystem-v2-bind|".toByteArray(Charsets.UTF_8))
        md.update(serverDeviceId.toByteArray(Charsets.UTF_8))
        md.update("|".toByteArray(Charsets.UTF_8))
        md.update(serverEd25519Pub)
        md.update(serverNonce)
        md.update(clientNonce)
        md.update(serverX25519Pub)
        md.update(clientX25519Pub)
        if (serverHelloHash != null && clientHelloHash != null) {
            md.update(serverHelloHash)
            md.update(clientHelloHash)
        }
        return md.digest()
    }
}

class EphemeralKeypairKt private constructor(
    private val priv: X25519PrivateKeyParameters,
    val publicBytes: ByteArray
) {
    companion object {
        private val rng = SecureRandom()
        fun generate(): EphemeralKeypairKt {
            val priv = X25519PrivateKeyParameters(rng)
            val pub = priv.generatePublicKey().encoded
            return EphemeralKeypairKt(priv, pub)
        }

        fun fromSecretBytes(bytes: ByteArray): EphemeralKeypairKt {
            val priv = X25519PrivateKeyParameters(bytes, 0)
            val pub = priv.generatePublicKey().encoded
            return EphemeralKeypairKt(priv, pub)
        }
    }

    fun publicBase64(): String = CryptoPrimitives.encodeBase64(publicBytes)

    fun deriveChannel(
        isServer: Boolean,
        serverDeviceId: String,
        serverEd25519Pub: ByteArray,
        serverNonce: ByteArray,
        clientNonce: ByteArray,
        peerEphemeralPub: ByteArray,
        serverHelloHash: ByteArray? = null,
        clientHelloHash: ByteArray? = null
    ): SecureChannelKt {
        require(peerEphemeralPub.size == 32) { "Invalid peer X25519 pubkey" }
        val shared = ByteArray(32)
        priv.generateSecret(X25519PublicKeyParameters(peerEphemeralPub, 0), shared, 0)
        if (shared.all { it == 0.toByte() }) {
            throw SecurityException("Rejected low-order X25519 ephemeral key")
        }

        val srvPub = if (isServer) publicBytes else peerEphemeralPub
        val cliPub = if (isServer) peerEphemeralPub else publicBytes

        val salt = ByteArray(64)
        System.arraycopy(serverNonce, 0, salt, 0, 32)
        System.arraycopy(clientNonce, 0, salt, 32, 32)

        val c2sInfo = ByteArray(17 + 64)
        System.arraycopy("ecosystem-v2-c2s|".toByteArray(Charsets.UTF_8), 0, c2sInfo, 0, 17)
        System.arraycopy(srvPub, 0, c2sInfo, 17, 32)
        System.arraycopy(cliPub, 0, c2sInfo, 49, 32)

        val s2cInfo = ByteArray(17 + 64)
        System.arraycopy("ecosystem-v2-s2c|".toByteArray(Charsets.UTF_8), 0, s2cInfo, 0, 17)
        System.arraycopy(srvPub, 0, s2cInfo, 17, 32)
        System.arraycopy(cliPub, 0, s2cInfo, 49, 32)

        val c2sKey = hkdfExpand32(shared, salt, c2sInfo)
        val s2cKey = hkdfExpand32(shared, salt, s2cInfo)

        val sendKey = if (isServer) s2cKey else c2sKey
        val recvKey = if (isServer) c2sKey else s2cKey
        val binding = CryptoPrimitives.computeChannelBinding(
            serverDeviceId,
            serverEd25519Pub,
            serverNonce,
            clientNonce,
            srvPub,
            cliPub,
            serverHelloHash,
            clientHelloHash
        )
        return SecureChannelKt(sendKey, recvKey, binding)
    }

    private fun hkdfExpand32(ikm: ByteArray, salt: ByteArray, info: ByteArray): ByteArray {
        val hkdf = HKDFBytesGenerator(SHA256Digest())
        hkdf.init(HKDFParameters(ikm, salt, info))
        val out = ByteArray(32)
        hkdf.generateBytes(out, 0, 32)
        return out
    }
}

class SecureChannelKt(
    private val sendKey: ByteArray,
    private val recvKey: ByteArray,
    val channelBinding: ByteArray
) {
    private var sendCounter: Long = 0L
    private var recvCounter: Long = 0L

    fun authCode(): String = CryptoPrimitives.shortAuthCode(channelBinding)

    private fun buildNonce(counter: Long): ByteArray {
        val buf = ByteBuffer.allocate(12).order(ByteOrder.LITTLE_ENDIAN)
        buf.putInt(0)
        buf.putLong(counter)
        return buf.array()
    }

    private fun buildAad(counter: Long): ByteArray {
        val buf = ByteBuffer.allocate(27).order(ByteOrder.LITTLE_ENDIAN)
        buf.put("ecosystem-v2-frame|".toByteArray(Charsets.UTF_8))
        buf.putLong(counter)
        return buf.array()
    }

    @Synchronized
    fun sealBytes(plaintext: ByteArray): Pair<Long, ByteArray> {
        val counter = sendCounter++
        val cipher = ChaCha20Poly1305()
        cipher.init(true, AEADParameters(KeyParameter(sendKey), 128, buildNonce(counter), buildAad(counter)))
        val out = ByteArray(cipher.getOutputSize(plaintext.size))
        var len = cipher.processBytes(plaintext, 0, plaintext.size, out, 0)
        len += cipher.doFinal(out, len)
        return Pair(counter, out.copyOf(len))
    }

    @Synchronized
    fun openBytes(counter: Long, ciphertext: ByteArray): ByteArray {
        if (counter != recvCounter) {
            throw SecurityException("AEAD counter mismatch (expected $recvCounter, got $counter)")
        }
        val cipher = ChaCha20Poly1305()
        cipher.init(false, AEADParameters(KeyParameter(recvKey), 128, buildNonce(counter), buildAad(counter)))
        val out = ByteArray(cipher.getOutputSize(ciphertext.size))
        var len = cipher.processBytes(ciphertext, 0, ciphertext.size, out, 0)
        len += cipher.doFinal(out, len)
        recvCounter++
        return out.copyOf(len)
    }

    @Synchronized
    fun encryptText(plaintext: String): Pair<Long, String> {
        val (counter, ct) = sealBytes(plaintext.toByteArray(Charsets.UTF_8))
        return Pair(counter, CryptoPrimitives.encodeBase64(ct))
    }

    @Synchronized
    fun decryptText(counter: Long, ciphertextB64: String): String {
        val ct = CryptoPrimitives.decodeBase64(ciphertextB64)
            ?: throw SecurityException("Invalid base64 ciphertext")
        return String(openBytes(counter, ct), Charsets.UTF_8)
    }
}

/**
 * Pure-JVM stateful PIN + trusted-peer + session-token engine (unit-tested directly on JVM).
 */
class PairingPolicyEngine(
    private val clockMs: () -> Long = { System.currentTimeMillis() }
) {
    companion object {
        const val MAX_PIN_ATTEMPTS = 5
        const val PIN_COOLDOWN_MS = 30_000L
        const val DEFAULT_PAIRING_WINDOW_MS = 120_000L
        const val SESSION_TOKEN_TTL_MS = 24L * 60L * 60L * 1000L
        private val rng = SecureRandom()
    }

    private val pinLock = Any()
    private var activePin: String = generateRandomPin()
    private var pairingExpiresAtMs: Long = 0L // OFF by default
    private var failedAttempts: Int = 0
    private var cooldownUntilMs: Long = 0L

    private val trustedPeers = ConcurrentHashMap<String, String>()
    private data class SessionEntry(val deviceId: String, val issuedAtMs: Long)
    private val sessions = ConcurrentHashMap<String, SessionEntry>()

    private fun generateRandomPin(): String = "%06d".format(rng.nextInt(1_000_000))

    fun loadTrustedMap(map: Map<String, String>) {
        trustedPeers.clear()
        trustedPeers.putAll(map)
    }

    fun exportTrustedMap(): Map<String, String> = HashMap(trustedPeers)

    fun enablePairingMode(durationMs: Long = DEFAULT_PAIRING_WINDOW_MS): String = synchronized(pinLock) {
        activePin = generateRandomPin()
        pairingExpiresAtMs = clockMs() + durationMs
        failedAttempts = 0
        cooldownUntilMs = 0L
        activePin
    }

    fun disablePairingMode() = synchronized(pinLock) {
        pairingExpiresAtMs = 0L
        activePin = generateRandomPin()
        failedAttempts = 0
    }

    fun pairingRemainingSecs(): Long = synchronized(pinLock) {
        val rem = pairingExpiresAtMs - clockMs()
        if (rem > 0L) ((rem + 999L) / 1000L) else {
            pairingExpiresAtMs = 0L
            0L
        }
    }

    fun isPairingOpen(): Boolean = pairingRemainingSecs() > 0L

    fun currentPinOrNull(): String? = synchronized(pinLock) {
        if (clockMs() < pairingExpiresAtMs) activePin else null
    }

    fun isTrusted(deviceId: String): Boolean = trustedPeers.containsKey(deviceId)

    fun verifyTrustedPeer(deviceId: String, channelBinding: ByteArray, signatureB64: String): Boolean {
        val storedKey = trustedPeers[deviceId] ?: return false
        return CryptoPrimitives.ed25519Verify(storedKey, channelBinding, signatureB64)
    }

    fun verifyAndPair(
        pin: String,
        deviceId: String,
        publicKeyB64: String,
        signatureB64: String,
        channelBinding: ByteArray
    ): String? {
        if (!CryptoPrimitives.ed25519Verify(publicKeyB64, channelBinding, signatureB64)) {
            return "Proof-of-possession Ed25519 signature verification failed"
        }

        synchronized(pinLock) {
            val now = clockMs()
            if (now >= pairingExpiresAtMs) {
                pairingExpiresAtMs = 0L
                return "Pairing mode is closed — enable Pairing Mode on TV first"
            }

            if (cooldownUntilMs > now) {
                val remSec = ((cooldownUntilMs - now) / 1000L).coerceAtLeast(1L)
                return "Too many failed PIN attempts. PIN rotated — retry in ${remSec}s"
            }
            if (cooldownUntilMs > 0L) {
                cooldownUntilMs = 0L
                failedAttempts = 0
            }

            if (!CryptoPrimitives.constantTimeEquals(pin, activePin)) {
                failedAttempts += 1
                if (failedAttempts >= MAX_PIN_ATTEMPTS) {
                    activePin = generateRandomPin()
                    failedAttempts = 0
                    cooldownUntilMs = now + PIN_COOLDOWN_MS
                    return "Too many failed PIN attempts. PIN rotated — retry in ${PIN_COOLDOWN_MS / 1000}s"
                }
                return "Invalid 6-digit pairing PIN"
            }

            // Accepted: rotate PIN and close window
            activePin = generateRandomPin()
            pairingExpiresAtMs = 0L
            failedAttempts = 0
            cooldownUntilMs = 0L
        }

        trustedPeers[deviceId] = publicKeyB64
        return null
    }

    fun revokePeer(deviceId: String): Boolean {
        val removed = trustedPeers.remove(deviceId) != null
        sessions.entries.removeIf { it.value.deviceId == deviceId }
        return removed
    }

    fun admitCirclePeer(deviceId: String, publicKeyB64: String) {
        if (deviceId.isNotBlank() && publicKeyB64.isNotBlank()) {
            trustedPeers[deviceId] = publicKeyB64
        }
    }

    fun issueSessionToken(deviceId: String): String {
        val now = clockMs()
        sessions.entries.removeIf { now - it.value.issuedAtMs >= SESSION_TOKEN_TTL_MS }
        val token = CryptoPrimitives.generateHexToken(32)
        sessions[token] = SessionEntry(deviceId, now)
        return token
    }

    fun validateSessionToken(candidate: String?): String? {
        if (candidate.isNullOrBlank()) return null
        val now = clockMs()
        var matched: String? = null
        for ((stored, entry) in sessions.entries) {
            if (now - entry.issuedAtMs >= SESSION_TOKEN_TTL_MS) continue
            if (CryptoPrimitives.constantTimeEquals(stored, candidate)) {
                matched = entry.deviceId
            }
        }
        return matched
    }

    fun revokeSessionToken(token: String?) {
        if (token != null) sessions.remove(token)
    }
}

/**
 * Hardware-backed Android Keystore AES-256-GCM secret wrapper.
 * Ensures the Ed25519 private seed and FastInputDaemon token are NEVER stored in plaintext in SharedPreferences.
 */
object AndroidKeystoreWrapper {
    private const val ANDROID_KEYSTORE = "AndroidKeyStore"
    private const val KEY_ALIAS = "ecosystem_ed25519_wrap_key"
    private const val GCM_IV_LEN = 12
    private const val GCM_TAG_BITS = 128

    private fun getOrCreateKey(): SecretKey {
        val ks = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
        val existing = ks.getKey(KEY_ALIAS, null) as? SecretKey
        if (existing != null) return existing

        val spec = KeyGenParameterSpec.Builder(
            KEY_ALIAS,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .build()

        val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, ANDROID_KEYSTORE)
        gen.init(spec)
        return gen.generateKey()
    }

    fun encrypt(plaintext: ByteArray): String {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, getOrCreateKey())
        val iv = cipher.iv
        val ct = cipher.doFinal(plaintext)
        val combined = ByteArray(iv.size + ct.size)
        System.arraycopy(iv, 0, combined, 0, iv.size)
        System.arraycopy(ct, 0, combined, iv.size, ct.size)
        return CryptoPrimitives.encodeBase64(combined)
    }

    fun decrypt(encoded: String): ByteArray? {
        return try {
            val combined = CryptoPrimitives.decodeBase64(encoded) ?: return null
            if (combined.size <= GCM_IV_LEN) return null
            val iv = combined.copyOfRange(0, GCM_IV_LEN)
            val ct = combined.copyOfRange(GCM_IV_LEN, combined.size)
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.DECRYPT_MODE, getOrCreateKey(), GCMParameterSpec(GCM_TAG_BITS, iv))
            cipher.doFinal(ct)
        } catch (_: Exception) {
            null
        }
    }
}

/**
 * Android-backed security store wrapping all secrets in Android Keystore AES-256-GCM
 * and persisting trusted peers & pinned server keys safely.
 */
class DeviceSecurityStore(context: Context) {
    companion object {
        private const val PREFS_NAME = "ecosystem_security_store"
        private const val KEY_SEED_ENC = "ed25519_seed_keystore_gcm"
        private const val KEY_LEGACY_SEED_PLAIN = "ed25519_seed_b64"
        private const val KEY_TRUSTED_PEERS = "trusted_peers_json"
        private const val KEY_PINNED_SERVERS = "pinned_servers_json"
        private const val KEY_FAST_INPUT_TOKEN_ENC = "fast_input_token_keystore_gcm"
        private const val KEY_LEGACY_FAST_TOKEN_PLAIN = "fast_input_token"
        private const val KEY_TRUST_CIRCLE_STATE = "trust_circle_state_json"
    }

    private val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
    val policy = PairingPolicyEngine()
    val trustCircle = TrustCirclePolicy()

    init {
        loadTrustedPeersIntoPolicy()
        trustCircle.loadStateJson(prefs.getString(KEY_TRUST_CIRCLE_STATE, null))
        migrateLegacyPlaintextSecrets()
    }

    private fun migrateLegacyPlaintextSecrets() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.M) return
        val legacySeed = prefs.getString(KEY_LEGACY_SEED_PLAIN, null)
        if (!legacySeed.isNullOrBlank()) {
            val raw = CryptoPrimitives.decodeBase64(legacySeed)
            if (raw != null && raw.size == 32) {
                prefs.edit()
                    .putString(KEY_SEED_ENC, AndroidKeystoreWrapper.encrypt(raw))
                    .remove(KEY_LEGACY_SEED_PLAIN)
                    .apply()
            } else {
                prefs.edit().remove(KEY_LEGACY_SEED_PLAIN).apply()
            }
        }
        val legacyToken = prefs.getString(KEY_LEGACY_FAST_TOKEN_PLAIN, null)
        if (!legacyToken.isNullOrBlank()) {
            prefs.edit()
                .putString(
                    KEY_FAST_INPUT_TOKEN_ENC,
                    AndroidKeystoreWrapper.encrypt(legacyToken.toByteArray(Charsets.UTF_8))
                )
                .remove(KEY_LEGACY_FAST_TOKEN_PLAIN)
                .apply()
        }
    }

    @Synchronized
    fun getOrCreateSeedBytes(): ByteArray {
        val enc = prefs.getString(KEY_SEED_ENC, null)
        if (!enc.isNullOrBlank()) {
            val dec = AndroidKeystoreWrapper.decrypt(enc)
            if (dec != null && dec.size == 32) return dec
        }
        val seed = CryptoPrimitives.generateNonce()
        prefs.edit()
            .putString(KEY_SEED_ENC, AndroidKeystoreWrapper.encrypt(seed))
            .remove(KEY_LEGACY_SEED_PLAIN)
            .apply()
        return seed
    }

    @Synchronized
    fun setSeedBase64(seedB64: String) {
        val decoded = CryptoPrimitives.decodeBase64(seedB64) ?: return
        if (decoded.size == 32) {
            prefs.edit()
                .putString(KEY_SEED_ENC, AndroidKeystoreWrapper.encrypt(decoded))
                .remove(KEY_LEGACY_SEED_PLAIN)
                .apply()
        }
    }

    fun publicKeyBytes(): ByteArray = CryptoPrimitives.ed25519PublicFromSeed(getOrCreateSeedBytes())

    fun publicKeyBase64(): String = CryptoPrimitives.encodeBase64(publicKeyBytes())

    fun fingerprint(): String = CryptoPrimitives.sha256Fingerprint(publicKeyBytes())

    fun signBytes(message: ByteArray): String = CryptoPrimitives.ed25519Sign(getOrCreateSeedBytes(), message)

    fun signServerHandshake(
        deviceId: String,
        serverNonce: ByteArray,
        serverEphPub: ByteArray,
        serverHelloHash: ByteArray? = null
    ): String {
        val transcript = CryptoPrimitives.serverHandshakeTranscript(
            deviceId, serverNonce, serverEphPub, serverHelloHash
        )
        return signBytes(transcript)
    }

    @Synchronized
    fun getOrCreateFastInputToken(): String {
        val enc = prefs.getString(KEY_FAST_INPUT_TOKEN_ENC, null)
        if (!enc.isNullOrBlank()) {
            val dec = AndroidKeystoreWrapper.decrypt(enc)?.toString(Charsets.UTF_8)
            if (!dec.isNullOrBlank() && dec.length >= 32) return dec
        }
        val generated = CryptoPrimitives.generateHexToken(32)
        prefs.edit()
            .putString(
                KEY_FAST_INPUT_TOKEN_ENC,
                AndroidKeystoreWrapper.encrypt(generated.toByteArray(Charsets.UTF_8))
            )
            .remove(KEY_LEGACY_FAST_TOKEN_PLAIN)
            .apply()
        return generated
    }

    @Synchronized
    private fun loadTrustedPeersIntoPolicy() {
        val raw = prefs.getString(KEY_TRUSTED_PEERS, null) ?: return
        try {
            val obj = JSONObject(raw)
            val map = HashMap<String, String>()
            val keys = obj.keys()
            while (keys.hasNext()) {
                val k = keys.next()
                map[k] = obj.getString(k)
            }
            policy.loadTrustedMap(map)
        } catch (_: Exception) {
        }
    }

    @Synchronized
    private fun persistTrustedPeers() {
        val obj = JSONObject()
        for ((k, v) in policy.exportTrustedMap()) {
            obj.put(k, v)
        }
        prefs.edit().putString(KEY_TRUSTED_PEERS, obj.toString()).apply()
    }

    @Synchronized
    fun savePinnedServerKey(serverDeviceId: String, serverPublicKeyB64: String) {
        val raw = prefs.getString(KEY_PINNED_SERVERS, null)
        val obj = if (raw != null) try { JSONObject(raw) } catch (_: Exception) { JSONObject() } else JSONObject()
        obj.put(serverDeviceId, serverPublicKeyB64)
        prefs.edit().putString(KEY_PINNED_SERVERS, obj.toString()).apply()
    }

    @Synchronized
    fun getPinnedServerKey(serverDeviceId: String): String? {
        val raw = prefs.getString(KEY_PINNED_SERVERS, null) ?: return null
        return try {
            val v = JSONObject(raw).optString(serverDeviceId, "")
            v.ifBlank { null }
        } catch (_: Exception) {
            null
        }
    }

    fun verifyAndPair(
        pin: String,
        deviceId: String,
        publicKeyB64: String,
        signatureB64: String,
        channelBinding: ByteArray
    ): String? {
        val err = policy.verifyAndPair(pin, deviceId, publicKeyB64, signatureB64, channelBinding)
        if (err == null) {
            persistTrustedPeers()
        }
        return err
    }

    fun revokePeer(deviceId: String): Boolean {
        val removed = policy.revokePeer(deviceId)
        if (removed) persistTrustedPeers()
        return removed
    }

    @Synchronized
    private fun persistTrustCircleState() {
        prefs.edit().putString(KEY_TRUST_CIRCLE_STATE, trustCircle.exportStateJson()).apply()
    }

    @Synchronized
    fun myCertificateJson(deviceId: String): JSONObject? {
        return trustCircle.certificateFor(deviceId)?.toJson()
    }

    @Synchronized
    fun applyTrustCircleSync(obj: JSONObject): Result<List<String>> {
        val res = trustCircle.applySyncJson(obj)
        if (res.isSuccess) {
            val revoked = res.getOrNull().orEmpty()
            var peerChanged = false
            for (revId in revoked) {
                if (policy.revokePeer(revId)) {
                    peerChanged = true
                }
            }
            for (cert in trustCircle.validCertificates()) {
                if (!policy.isTrusted(cert.deviceId)) {
                    policy.admitCirclePeer(cert.deviceId, cert.devicePubkey)
                    peerChanged = true
                }
                if (getPinnedServerKey(cert.deviceId) == null) {
                    savePinnedServerKey(cert.deviceId, cert.devicePubkey)
                }
            }
            if (peerChanged) persistTrustedPeers()
            persistTrustCircleState()
        }
        return res
    }

    @Synchronized
    fun verifyAndAdmitCirclePeer(
        deviceId: String,
        channelBinding: ByteArray,
        signatureB64: String,
        certObj: JSONObject?
    ): Boolean {
        val cert = DeviceCert.fromJson(certObj) ?: return false
        val verified = trustCircle.verifyPeerCertificateAndSignature(
            deviceId, channelBinding, signatureB64, cert
        ) ?: return false
        policy.admitCirclePeer(deviceId, verified.devicePubkey)
        persistTrustedPeers()
        persistTrustCircleState()
        return true
    }

    @Synchronized
    fun verifyServerCertificate(
        serverDeviceId: String,
        serverPubkeyB64: String,
        certObj: JSONObject?
    ): Boolean {
        if (trustCircle.isRevoked(serverDeviceId)) return false
        val cert = DeviceCert.fromJson(certObj) ?: return false
        val ok = trustCircle.verifyServerCertificate(serverDeviceId, serverPubkeyB64, cert)
        if (ok) {
            savePinnedServerKey(serverDeviceId, serverPubkeyB64)
            persistTrustCircleState()
        }
        return ok
    }
}
