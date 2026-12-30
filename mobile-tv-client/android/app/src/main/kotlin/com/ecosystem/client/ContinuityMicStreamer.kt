package com.ecosystem.client

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.util.Log
import androidx.core.content.ContextCompat
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okio.ByteString
import org.json.JSONArray
import org.json.JSONObject
import java.nio.ByteBuffer
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.math.sqrt

/**
 * Continuity Microphone streamer (Android VOICE_COMMUNICATION AudioRecord -> AEAD binary PCM -> Linux PipeWire Pixel_Mic).
 */
class ContinuityMicStreamer(
    private val context: Context,
    private val wsUrl: String,
    private val deviceId: String,
    private val securityStore: DeviceSecurityStore,
    private val sampleRate: Int = 48000,
    private val channels: Int = 1
) {
    companion object {
        private const val TAG = "EcosystemMic"
        // 20 ms of 48 kHz mono 16-bit PCM = 960 samples * 2 bytes = 1,920 bytes
        private const val FRAME_BYTES = 1920

        fun computeRmsLevelPct(pcm: ByteArray, length: Int): Int {
            val usable = length.coerceAtMost(pcm.size)
            val samples = usable / 2
            if (samples <= 0) return 0
            var sumSq = 0.0
            var i = 0
            while (i + 1 < usable) {
                val lo = pcm[i].toInt() and 0xFF
                val hi = pcm[i + 1].toInt()
                val s = ((hi shl 8) or lo).toShort().toDouble() / 32768.0
                sumSq += s * s
                i += 2
            }
            val rms = sqrt(sumSq / samples.toDouble())
            return (rms * 260.0).toInt().coerceIn(0, 100)
        }
    }

    private val running = AtomicBoolean(false)
    private val streamReady = AtomicBoolean(false)
    private val client = OkHttpClient.Builder()
        .pingInterval(15, TimeUnit.SECONDS)
        .build()

    @Volatile private var socket: WebSocket? = null
    @Volatile private var channel: SecureChannelKt? = null
    @Volatile private var recorder: AudioRecord? = null
    @Volatile var statusText: String = "idle"
        private set
    @Volatile var lastError: String? = null
        private set
    @Volatile private var sentChunks: Long = 0L
    @Volatile private var levelPct: Int = 0
    private var captureThread: Thread? = null

    fun isRunning(): Boolean = running.get()

    fun getSentChunks(): Long = sentChunks

    fun getLevelPct(): Int = if (running.get()) levelPct else 0

    fun start(): Boolean {
        if (ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO)
            != PackageManager.PERMISSION_GRANTED
        ) {
            lastError = "Microphone permission not granted"
            statusText = "error"
            Log.w(TAG, "Cannot start Continuity Mic: RECORD_AUDIO permission not granted")
            return false
        }
        if (!running.compareAndSet(false, true)) return true

        sentChunks = 0L
        levelPct = 0
        lastError = null
        statusText = "connecting"

        val req = Request.Builder().url(wsUrl).build()
        socket = client.newWebSocket(req, object : WebSocketListener() {
            override fun onMessage(webSocket: WebSocket, text: String) {
                handleText(webSocket, text)
            }

            override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                lastError = t.message ?: "Mic WebSocket connection failed"
                statusText = "error"
                Log.e(TAG, "Mic WebSocket failure: ${t.message}")
                stop()
            }

            override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                stop()
            }
        })
        return true
    }

    private fun handleText(ws: WebSocket, raw: String) {
        try {
            val outer = JSONObject(raw)
            val type = outer.optString("type")
            if (type == "auth_challenge") {
                val serverId = outer.optString("device_id", "")
                val srvNonce = CryptoPrimitives.decodeBase64(outer.optString("nonce", "")) ?: return
                val srvEph = CryptoPrimitives.decodeBase64(outer.optString("ephemeral_pubkey", "")) ?: return
                val srvPubB64 = outer.optString("server_pubkey", "")
                val srvPub = CryptoPrimitives.decodeBase64(srvPubB64) ?: return
                val srvSig = outer.optString("server_signature", "")

                if (securityStore.trustCircle.isRevoked(serverId)) {
                    lastError = "PC identity revoked"
                    statusText = "error"
                    ws.close(4003, "Revoked server")
                    return
                }
                val pinned = securityStore.getPinnedServerKey(serverId)
                val trustedByPin = pinned != null && CryptoPrimitives.constantTimeEquals(pinned, srvPubB64)
                val trustedByCircle = pinned == null && securityStore.verifyServerCertificate(
                    serverId,
                    srvPubB64,
                    outer.optJSONObject("device_cert")
                )
                if (!trustedByPin && !trustedByCircle) {
                    lastError = "PC identity not trusted"
                    statusText = "error"
                    ws.close(4003, "Unpinned server")
                    return
                }
                val srvProto = outer.optJSONObject("proto")
                val srvCapsArr = outer.optJSONArray("caps")
                val srvHelloHash = if (srvProto != null && srvCapsArr != null) {
                    val caps = (0 until srvCapsArr.length()).map { srvCapsArr.getString(it) }
                    CryptoPrimitives.helloCapsHash(
                        srvProto.optInt("major", 1),
                        srvProto.optInt("minor", 0),
                        caps
                    )
                } else null

                val transcript = CryptoPrimitives.serverHandshakeTranscript(serverId, srvNonce, srvEph, srvHelloHash)
                if (!CryptoPrimitives.ed25519Verify(srvPubB64, transcript, srvSig)) {
                    lastError = "Bad PC signature"
                    statusText = "error"
                    ws.close(4003, "Bad signature")
                    return
                }

                val myCaps = listOf("clipboard", "files.v2", "input", "mic_stream")
                val cliHelloHash = if (srvHelloHash != null) {
                    CryptoPrimitives.helloCapsHash(1, 1, myCaps)
                } else null

                val cliEph = EphemeralKeypairKt.generate()
                val cliNonce = CryptoPrimitives.generateNonce()
                ws.send(
                    JSONObject()
                        .put("type", "key_exchange")
                        .put("device_id", deviceId)
                        .put("timestamp", System.currentTimeMillis())
                        .put("ephemeral_pubkey", cliEph.publicBase64())
                        .put("client_nonce", CryptoPrimitives.encodeBase64(cliNonce))
                        .put("proto", JSONObject().put("major", 1).put("minor", 1))
                        .put("caps", JSONArray(myCaps))
                        .put("app_version", "2.0.0")
                        .toString()
                )

                val ch = cliEph.deriveChannel(
                    isServer = false,
                    serverDeviceId = serverId,
                    serverEd25519Pub = srvPub,
                    serverNonce = srvNonce,
                    clientNonce = cliNonce,
                    peerEphemeralPub = srvEph,
                    serverHelloHash = srvHelloHash,
                    clientHelloHash = cliHelloHash
                )
                channel = ch

                val sig = securityStore.signBytes(ch.channelBinding)
                val authRespObj = JSONObject()
                    .put("type", "auth_response")
                    .put("device_id", deviceId)
                    .put("timestamp", System.currentTimeMillis())
                    .put("signature", sig)
                securityStore.myCertificateJson(deviceId)?.let {
                    authRespObj.put("device_cert", it)
                }
                sendEncrypted(ws, ch, authRespObj.toString())
                return
            }

            if (type != "encrypted_frame") return
            val ch = channel ?: return
            val dec = ch.decryptText(outer.optLong("counter", -1L), outer.optString("ciphertext", ""))
            val inner = JSONObject(dec)
            when (inner.optString("type")) {
                "auth_result" -> {
                    if (inner.optBoolean("authenticated", false)) {
                        sendEncrypted(
                            ws,
                            ch,
                            JSONObject()
                                .put("type", "stream_open")
                                .put("device_id", deviceId)
                                .put("timestamp", System.currentTimeMillis())
                                .put("stream_kind", "mic_in")
                                .put("sample_rate", sampleRate)
                                .put("channels", channels)
                                .toString()
                        )
                    } else {
                        lastError = "Mic auth rejected: ${inner.optString("reason")}"
                        statusText = "error"
                        stop()
                    }
                }
                "ack" -> {
                    if (inner.optString("status") == "ok" && streamReady.compareAndSet(false, true)) {
                        startRecordingLoop()
                    }
                }
            }
        } catch (e: Exception) {
            lastError = e.message ?: "Mic stream error"
            statusText = "error"
            Log.e(TAG, "Mic stream error: ${e.message}", e)
            stop()
        }
    }

    @SuppressLint("MissingPermission")
    private fun startRecordingLoop() {
        val chConfig = if (channels == 2) {
            AudioFormat.CHANNEL_IN_STEREO
        } else {
            AudioFormat.CHANNEL_IN_MONO
        }
        val minBuf = AudioRecord.getMinBufferSize(
            sampleRate,
            chConfig,
            AudioFormat.ENCODING_PCM_16BIT
        ).coerceAtLeast(FRAME_BYTES * 4)

        val rec = AudioRecord(
            MediaRecorder.AudioSource.VOICE_COMMUNICATION,
            sampleRate,
            chConfig,
            AudioFormat.ENCODING_PCM_16BIT,
            minBuf
        )
        if (rec.state != AudioRecord.STATE_INITIALIZED) {
            lastError = "AudioRecord failed to initialize"
            statusText = "error"
            Log.e(TAG, "AudioRecord failed to initialize")
            rec.release()
            stop()
            return
        }
        recorder = rec
        rec.startRecording()
        statusText = "streaming"
        lastError = null

        captureThread = Thread({
            val buf = ByteArray(FRAME_BYTES)
            Log.i(TAG, "Continuity Mic streaming active (${sampleRate}Hz ${channels}ch)")
            while (running.get() && streamReady.get()) {
                val read = rec.read(buf, 0, buf.size)
                if (read <= 0) continue
                levelPct = computeRmsLevelPct(buf, read)
                val ws = socket ?: break
                val ch = channel ?: break
                if (ws.queueSize() > 128 * 1024L) continue
                try {
                    val pcm = if (read == buf.size) buf else buf.copyOfRange(0, read)
                    val (counter, ct) = ch.sealBytes(pcm)
                    val out = ByteBuffer.allocate(4 + ct.size)
                    out.putInt(counter.toInt())
                    out.put(ct)
                    ws.send(ByteString.of(*out.array()))
                    sentChunks += 1
                } catch (_: Exception) {
                    break
                }
            }
            stop()
        }, "ecosystem-continuity-mic").apply { start() }
    }

    private fun sendEncrypted(ws: WebSocket, ch: SecureChannelKt, plaintext: String) {
        val (c, ct) = ch.encryptText(plaintext)
        ws.send(
            JSONObject()
                .put("type", "encrypted_frame")
                .put("device_id", deviceId)
                .put("timestamp", System.currentTimeMillis())
                .put("counter", c)
                .put("ciphertext", ct)
                .toString()
        )
    }

    fun stop() {
        if (!running.compareAndSet(true, false)) return
        streamReady.set(false)
        levelPct = 0
        if (statusText != "error") {
            statusText = "stopped"
        }
        try {
            recorder?.stop()
            recorder?.release()
        } catch (_: Exception) {}
        recorder = null
        try { socket?.close(1000, "Mic stopped") } catch (_: Exception) {}
        socket = null
        channel = null
        captureThread = null
        Log.i(TAG, "Continuity Mic stopped (chunks=$sentChunks)")
    }
}
