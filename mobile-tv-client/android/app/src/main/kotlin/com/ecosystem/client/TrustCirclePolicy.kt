package com.ecosystem.client

import org.json.JSONArray
import org.json.JSONObject
import java.util.concurrent.ConcurrentHashMap

/**
 * Pure-JVM representation of a Trust Circle root-signed Ed25519 device certificate,
 * matching `pc-client/src-tauri/src/trust_circle.rs::DeviceCertificate` byte-for-byte.
 */
data class DeviceCert(
    val circleId: String,
    val circlePubkey: String,
    val deviceId: String,
    val deviceName: String,
    val deviceType: String,
    val devicePubkey: String,
    val issuedAt: Long,
    val expiresAt: Long,
    val serial: Long,
    val signature: String
) {
    fun canonicalPayload(): ByteArray =
        "ecosystem-cert-v1|$circleId|$deviceId|$deviceType|$devicePubkey|$issuedAt|$expiresAt|$serial"
            .toByteArray(Charsets.UTF_8)

    fun toJson(): JSONObject = JSONObject()
        .put("circle_id", circleId)
        .put("circle_pubkey", circlePubkey)
        .put("device_id", deviceId)
        .put("device_name", deviceName)
        .put("device_type", deviceType)
        .put("device_pubkey", devicePubkey)
        .put("issued_at", issuedAt)
        .put("expires_at", expiresAt)
        .put("serial", serial)
        .put("signature", signature)

    companion object {
        fun fromJson(obj: JSONObject?): DeviceCert? {
            if (obj == null) return null
            val circleId = obj.optString("circle_id", "")
            val circlePub = obj.optString("circle_pubkey", "")
            val deviceId = obj.optString("device_id", "")
            val deviceName = obj.optString("device_name", "")
            val deviceType = obj.optString("device_type", "")
            val devicePub = obj.optString("device_pubkey", "")
            val issuedAt = obj.optLong("issued_at", -1L)
            val expiresAt = obj.optLong("expires_at", -1L)
            val serial = obj.optLong("serial", -1L)
            val signature = obj.optString("signature", "")
            if (circleId.isEmpty() || circlePub.isEmpty() || deviceId.isEmpty() ||
                deviceType.isEmpty() || devicePub.isEmpty() || signature.isEmpty() ||
                issuedAt < 0L || expiresAt < 0L || serial < 0L
            ) {
                return null
            }
            return DeviceCert(
                circleId = circleId,
                circlePubkey = circlePub,
                deviceId = deviceId,
                deviceName = deviceName.ifEmpty { deviceId },
                deviceType = deviceType,
                devicePubkey = devicePub,
                issuedAt = issuedAt,
                expiresAt = expiresAt,
                serial = serial,
                signature = signature
            )
        }
    }
}

/**
 * Pure-JVM parsed payload for `trust_circle_sync`.
 */
data class TrustCircleSyncData(
    val circleId: String,
    val circlePubkey: String,
    val certificates: List<DeviceCert>,
    val crlVersion: Long,
    val revokedDeviceIds: List<String>,
    val crlSignature: String
) {
    companion object {
        fun canonicalCrlPayload(circleId: String, crlVersion: Long, revokedIds: List<String>): ByteArray {
            val sorted = revokedIds.filter { it.isNotEmpty() }.distinct().sorted()
            return "ecosystem-crl-v1|$circleId|$crlVersion|${sorted.joinToString(",")}"
                .toByteArray(Charsets.UTF_8)
        }

        fun fromJson(obj: JSONObject?): TrustCircleSyncData? {
            if (obj == null) return null
            val circleId = obj.optString("circle_id", "")
            val circlePub = obj.optString("circle_pubkey", "")
            val crlVersion = obj.optLong("crl_version", 0L)
            val crlSig = obj.optString("crl_signature", "")
            if (circleId.isEmpty() || circlePub.isEmpty() || crlSig.isEmpty()) return null

            val certs = mutableListOf<DeviceCert>()
            val certArr = obj.optJSONArray("certificates") ?: JSONArray()
            for (i in 0 until certArr.length()) {
                val parsed = DeviceCert.fromJson(certArr.optJSONObject(i))
                if (parsed != null) certs.add(parsed)
            }

            val revoked = mutableListOf<String>()
            val revArr = obj.optJSONArray("revoked_device_ids") ?: JSONArray()
            for (i in 0 until revArr.length()) {
                val id = revArr.optString(i, "")
                if (id.isNotEmpty()) revoked.add(id)
            }

            return TrustCircleSyncData(
                circleId = circleId,
                circlePubkey = circlePub,
                certificates = certs,
                crlVersion = crlVersion,
                revokedDeviceIds = revoked,
                crlSignature = crlSig
            )
        }
    }
}

/**
 * Stateful, anti-rollback Trust Circle certificate & CRL verifier (pure-JVM testable).
 */
class TrustCirclePolicy(
    private val clockMs: () -> Long = { System.currentTimeMillis() }
) {
    private val lock = Any()
    private var circleId: String? = null
    private var circlePubkey: String? = null
    private var crlVersion: Long = 0L
    private val revokedDeviceIds = LinkedHashSet<String>()
    private val certificates = ConcurrentHashMap<String, DeviceCert>()

    fun pinnedCircleId(): String? = synchronized(lock) { circleId }
    fun pinnedCirclePubkey(): String? = synchronized(lock) { circlePubkey }
    fun currentCrlVersion(): Long = synchronized(lock) { crlVersion }

    fun isRevoked(deviceId: String): Boolean = synchronized(lock) {
        revokedDeviceIds.contains(deviceId)
    }

    fun validCertificates(): List<DeviceCert> = synchronized(lock) {
        val rootPub = circlePubkey ?: return@synchronized emptyList()
        val now = clockMs()
        certificates.values.filter {
            verifyCertWithParams(it, circleId, rootPub, revokedDeviceIds, now)
        }
    }

    fun certificateFor(deviceId: String): DeviceCert? = synchronized(lock) {
        val cert = certificates[deviceId] ?: return null
        val rootPub = circlePubkey ?: return null
        if (revokedDeviceIds.contains(deviceId)) return null
        if (!verifyCertWithParams(cert, circleId, rootPub, revokedDeviceIds, clockMs())) return null
        cert
    }

    fun verifyCertificate(cert: DeviceCert): Boolean = synchronized(lock) {
        val rootPub = circlePubkey ?: return false
        verifyCertWithParams(cert, circleId, rootPub, revokedDeviceIds, clockMs())
    }

    fun verifyServerCertificate(
        serverDeviceId: String,
        serverPubkeyB64: String,
        cert: DeviceCert?
    ): Boolean = synchronized(lock) {
        if (cert == null) return false
        if (cert.deviceId != serverDeviceId) return false
        if (!CryptoPrimitives.constantTimeEquals(cert.devicePubkey, serverPubkeyB64)) return false
        val rootPub = circlePubkey ?: return false
        if (!verifyCertWithParams(cert, circleId, rootPub, revokedDeviceIds, clockMs())) return false
        val prev = certificates[serverDeviceId]
        if (prev == null || cert.serial >= prev.serial) {
            certificates[serverDeviceId] = cert
        }
        true
    }

    fun verifyPeerCertificateAndSignature(
        sourceDeviceId: String,
        channelBinding: ByteArray,
        signatureB64: String,
        cert: DeviceCert?
    ): DeviceCert? {
        if (cert == null || cert.deviceId != sourceDeviceId) return null
        val validCert = synchronized(lock) {
            val rootPub = circlePubkey ?: return@synchronized false
            verifyCertWithParams(cert, circleId, rootPub, revokedDeviceIds, clockMs())
        }
        if (!validCert) return null
        if (!CryptoPrimitives.ed25519Verify(cert.devicePubkey, channelBinding, signatureB64)) {
            return null
        }
        synchronized(lock) {
            val prev = certificates[sourceDeviceId]
            if (prev == null || cert.serial >= prev.serial) {
                certificates[sourceDeviceId] = cert
            }
        }
        return cert
    }

    fun applySync(sync: TrustCircleSyncData): Result<List<String>> = synchronized(lock) {
        val pinnedPub = circlePubkey
        val pinnedId = circleId
        if (pinnedPub != null && !CryptoPrimitives.constantTimeEquals(pinnedPub, sync.circlePubkey)) {
            return Result.failure(SecurityException("circle_pubkey mismatch"))
        }
        if (pinnedId != null && pinnedId != sync.circleId) {
            return Result.failure(SecurityException("circle_id mismatch"))
        }
        if (sync.crlVersion < crlVersion) {
            return Result.failure(SecurityException("crl_version rollback rejected"))
        }

        val canonicalCrl = TrustCircleSyncData.canonicalCrlPayload(
            sync.circleId, sync.crlVersion, sync.revokedDeviceIds
        )
        if (!CryptoPrimitives.ed25519Verify(sync.circlePubkey, canonicalCrl, sync.crlSignature)) {
            return Result.failure(SecurityException("invalid CRL signature"))
        }

        val now = clockMs()
        val combinedRevoked = LinkedHashSet<String>(revokedDeviceIds)
        combinedRevoked.addAll(sync.revokedDeviceIds.filter { it.isNotEmpty() })

        for (cert in sync.certificates) {
            if (!verifyCertWithParams(cert, sync.circleId, sync.circlePubkey, combinedRevoked, now)) {
                return Result.failure(SecurityException("invalid certificate for ${cert.deviceId}"))
            }
        }

        circleId = sync.circleId
        circlePubkey = sync.circlePubkey
        crlVersion = sync.crlVersion
        revokedDeviceIds.clear()
        revokedDeviceIds.addAll(combinedRevoked)

        for (rev in combinedRevoked) {
            certificates.remove(rev)
        }
        for (cert in sync.certificates) {
            if (!combinedRevoked.contains(cert.deviceId)) {
                val prev = certificates[cert.deviceId]
                if (prev == null || cert.serial >= prev.serial) {
                    certificates[cert.deviceId] = cert
                }
            }
        }
        Result.success(combinedRevoked.toList())
    }

    fun applySyncJson(obj: JSONObject?): Result<List<String>> {
        val sync = TrustCircleSyncData.fromJson(obj)
            ?: return Result.failure(IllegalArgumentException("malformed trust_circle_sync payload"))
        return applySync(sync)
    }

    fun exportStateJson(): String = synchronized(lock) {
        val obj = JSONObject()
        obj.put("circle_id", circleId ?: "")
        obj.put("circle_pubkey", circlePubkey ?: "")
        obj.put("crl_version", crlVersion)
        obj.put("revoked_device_ids", JSONArray(revokedDeviceIds.toList()))
        val certArr = JSONArray()
        for (c in certificates.values) {
            certArr.put(c.toJson())
        }
        obj.put("certificates", certArr)
        obj.toString()
    }

    fun loadStateJson(raw: String?) {
        if (raw.isNullOrBlank()) return
        try {
            val obj = JSONObject(raw)
            val cid = obj.optString("circle_id", "").ifBlank { null }
            val cpub = obj.optString("circle_pubkey", "").ifBlank { null }
            val ver = obj.optLong("crl_version", 0L)
            val revArr = obj.optJSONArray("revoked_device_ids") ?: JSONArray()
            val certArr = obj.optJSONArray("certificates") ?: JSONArray()
            synchronized(lock) {
                circleId = cid
                circlePubkey = cpub
                crlVersion = ver
                revokedDeviceIds.clear()
                for (i in 0 until revArr.length()) {
                    val id = revArr.optString(i, "")
                    if (id.isNotEmpty()) revokedDeviceIds.add(id)
                }
                certificates.clear()
                for (i in 0 until certArr.length()) {
                    val c = DeviceCert.fromJson(certArr.optJSONObject(i))
                    if (c != null && !revokedDeviceIds.contains(c.deviceId)) {
                        certificates[c.deviceId] = c
                    }
                }
            }
        } catch (_: Exception) {
        }
    }

    companion object {
        private fun verifyCertWithParams(
            cert: DeviceCert,
            expectedCircleId: String?,
            expectedCirclePubkey: String,
            revokedIds: Set<String>,
            nowMs: Long
        ): Boolean {
            if (expectedCircleId != null && cert.circleId != expectedCircleId) return false
            if (!CryptoPrimitives.constantTimeEquals(cert.circlePubkey, expectedCirclePubkey)) {
                return false
            }
            if (revokedIds.contains(cert.deviceId)) return false
            if (nowMs > cert.expiresAt) return false
            return CryptoPrimitives.ed25519Verify(
                expectedCirclePubkey,
                cert.canonicalPayload(),
                cert.signature
            )
        }
    }
}
