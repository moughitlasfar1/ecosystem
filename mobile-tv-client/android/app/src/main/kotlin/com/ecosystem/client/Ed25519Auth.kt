package com.ecosystem.client

import android.content.Context
import android.util.Base64
import org.bouncycastle.crypto.params.Ed25519PrivateKeyParameters
import org.bouncycastle.crypto.params.Ed25519PublicKeyParameters
import org.bouncycastle.crypto.signers.Ed25519Signer
import org.json.JSONObject
import java.security.MessageDigest
import java.security.SecureRandom
import java.util.concurrent.ConcurrentHashMap

/**
 * Cryptographic identity, RFC 8032 Ed25519 signing/verification, SHA-256 fingerprinting,
 * constant-time 6-digit PIN management with brute-force lockout, and HTTP :8901 session tokens.
 */
class DeviceSecurityStore(context: Context) {
    companion object {
        private const val PREFS_NAME = "ecosystem_security_store"
        private const val KEY_SEED_B64 = "ed25519_seed_b64"
        private const val KEY_TRUSTED_PEERS = "trusted_peers_json"
        private const val KEY_FAST_INPUT_TOKEN = "fast_input_token"

        const val MAX_PIN_ATTEMPTS = 5
        const val PIN_COOLDOWN_MS = 30_000L
        const val SESSION_TOKEN_TTL_MS = 24L * 60L * 60L * 1000L

        private val rng = SecureRandom()

        fun generateNonce(): ByteArray = ByteArray(32).also { rng.nextBytes(it) }

        fun generateHexToken(numBytes: Int = 32): String {
            val bytes = ByteArray(numBytes)
            rng.nextBytes(bytes)
            return bytes.joinToString("") { "%02x".format(it) }
        }

        fun encodeBase64(bytes: ByteArray): String =
            Base64.encodeToString(bytes, Base64.NO_WRAP)

        fun decodeBase64(b64: String): ByteArray? = try {
            Base64.decode(b64, Base64.DEFAULT)
        } catch (_: Exception) {
            null
        }

        /** Computes 16-hex-char SHA-256 fingerprint over raw 32-byte Ed25519 public key bytes. */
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

        fun signWithSeed(seedB64: String, message: ByteArray): String? {
            val seed = decodeBase64(seedB64) ?: return null
            if (seed.size != 32) return null
            val priv = Ed25519PrivateKeyParameters(seed, 0)
            val signer = Ed25519Signer()
            signer.init(true, priv)
            signer.update(message, 0, message.size)
            return encodeBase64(signer.generateSignature())
        }

        fun verifySignature(publicKeyB64: String, message: ByteArray, signatureB64: String): Boolean {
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
    }

    private val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
    private val pinLock = Any()

    @Volatile
    private var activePin: String = generateRandomPin()
    private var failedAttempts: Int = 0
    private var cooldownUntilMs: Long = 0L

    private data class SessionEntry(val deviceId: String, val issuedAtMs: Long)
    private val sessions = ConcurrentHashMap<String, SessionEntry>()

    private fun generateRandomPin(): String = "%06d".format(rng.nextInt(1_000_000))

    @Synchronized
    fun getOrCreateSeedBytes(): ByteArray {
        val existing = prefs.getString(KEY_SEED_B64, null)?.let { decodeBase64(it) }
        if (existing != null && existing.size == 32) return existing
        val seed = ByteArray(32).also { rng.nextBytes(it) }
        prefs.edit().putString(KEY_SEED_B64, encodeBase64(seed)).apply()
        return seed
    }

    @Synchronized
    fun setSeedBase64(seedB64: String) {
        val decoded = decodeBase64(seedB64) ?: return
        if (decoded.size == 32) {
            prefs.edit().putString(KEY_SEED_B64, encodeBase64(decoded)).apply()
        }
    }

    fun publicKeyBytes(): ByteArray {
        val priv = Ed25519PrivateKeyParameters(getOrCreateSeedBytes(), 0)
        return priv.generatePublicKey().encoded
    }

    fun publicKeyBase64(): String = encodeBase64(publicKeyBytes())

    fun fingerprint(): String = sha256Fingerprint(publicKeyBytes())

    fun signNonce(nonce: ByteArray): String {
        val priv = Ed25519PrivateKeyParameters(getOrCreateSeedBytes(), 0)
        val signer = Ed25519Signer()
        signer.init(true, priv)
        signer.update(nonce, 0, nonce.size)
        return encodeBase64(signer.generateSignature())
    }

    @Synchronized
    fun getOrCreateFastInputToken(): String {
        val existing = prefs.getString(KEY_FAST_INPUT_TOKEN, null)
        if (!existing.isNullOrBlank() && existing.length >= 32) return existing
        val generated = generateHexToken(32)
        prefs.edit().putString(KEY_FAST_INPUT_TOKEN, generated).apply()
        return generated
    }

    fun currentPin(): String = synchronized(pinLock) { activePin }

    fun rotatePin(): String = synchronized(pinLock) {
        activePin = generateRandomPin()
        failedAttempts = 0
        cooldownUntilMs = 0L
        activePin
    }

    @Synchronized
    private fun loadTrustedPeers(): JSONObject {
        val raw = prefs.getString(KEY_TRUSTED_PEERS, null) ?: return JSONObject()
        return try {
            JSONObject(raw)
        } catch (_: Exception) {
            JSONObject()
        }
    }

    @Synchronized
    private fun saveTrustedPeer(deviceId: String, publicKeyB64: String) {
        val map = loadTrustedPeers()
        map.put(deviceId, publicKeyB64)
        prefs.edit().putString(KEY_TRUSTED_PEERS, map.toString()).apply()
    }

    @Synchronized
    fun isTrusted(deviceId: String): Boolean {
        return loadTrustedPeers().has(deviceId)
    }

    fun verifyTrustedPeer(deviceId: String, nonce: ByteArray, signatureB64: String): Boolean {
        val storedKey = synchronized(this) {
            loadTrustedPeers().optString(deviceId, "")
        }
        if (storedKey.isBlank()) return false
        return verifySignature(storedKey, nonce, signatureB64)
    }

    /**
     * Validates proof-of-possession signature over `nonce` and constant-time 6-digit PIN
     * with 5-attempt lockout + automatic PIN rotation + 30s cooldown.
     * Returns null on success, or an error reason string on failure.
     */
    fun verifyAndPair(
        pin: String,
        deviceId: String,
        publicKeyB64: String,
        signatureB64: String,
        nonce: ByteArray
    ): String? {
        if (!verifySignature(publicKeyB64, nonce, signatureB64)) {
            return "Proof-of-possession Ed25519 signature verification failed"
        }

        synchronized(pinLock) {
            val now = System.currentTimeMillis()
            if (cooldownUntilMs > now) {
                val remSec = ((cooldownUntilMs - now) / 1000L).coerceAtLeast(1L)
                return "Too many failed PIN attempts. PIN rotated — retry in ${remSec}s"
            }
            if (cooldownUntilMs > 0L) {
                cooldownUntilMs = 0L
                failedAttempts = 0
            }

            if (!constantTimeEquals(pin, activePin)) {
                failedAttempts += 1
                if (failedAttempts >= MAX_PIN_ATTEMPTS) {
                    activePin = generateRandomPin()
                    failedAttempts = 0
                    cooldownUntilMs = now + PIN_COOLDOWN_MS
                    return "Too many failed PIN attempts. PIN rotated — retry in ${PIN_COOLDOWN_MS / 1000}s"
                }
                return "Invalid 6-digit pairing PIN"
            }

            activePin = generateRandomPin()
            failedAttempts = 0
            cooldownUntilMs = 0L
        }

        saveTrustedPeer(deviceId, publicKeyB64)
        return null
    }

    fun issueSessionToken(deviceId: String): String {
        val now = System.currentTimeMillis()
        sessions.entries.removeIf { now - it.value.issuedAtMs >= SESSION_TOKEN_TTL_MS }
        val token = generateHexToken(32)
        sessions[token] = SessionEntry(deviceId, now)
        return token
    }

    fun validateSessionToken(candidate: String?): String? {
        if (candidate.isNullOrBlank()) return null
        val now = System.currentTimeMillis()
        var matched: String? = null
        for ((stored, entry) in sessions.entries) {
            if (now - entry.issuedAtMs >= SESSION_TOKEN_TTL_MS) continue
            if (constantTimeEquals(stored, candidate)) {
                matched = entry.deviceId
            }
        }
        return matched
    }

    fun revokeSessionToken(token: String?) {
        if (token != null) sessions.remove(token)
    }
}
