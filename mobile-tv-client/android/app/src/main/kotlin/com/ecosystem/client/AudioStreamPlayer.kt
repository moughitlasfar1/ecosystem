package com.ecosystem.client

import android.content.Context
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTrack
import android.os.Build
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

/**
 * Low-latency encrypted PipeWire audio receiver (`stream_open { stream_kind: "audio_out" }`).
 *
 * Opens a dedicated mutual-auth ChaCha20-Poly1305 WebSocket to the PC Hub `:8900`,
 * decrypts incoming `[u32 counter (BE)][AEAD ciphertext]` 20 ms 48 kHz stereo PCM frames,
 * and plays them directly through Android `AudioTrack` (works on both Phone and Android TV).
 */
class AudioStreamPlayer(
    private val context: Context,
    private val wsUrl: String,
    private val deviceId: String,
    private val securityStore: DeviceSecurityStore,
    private val sampleRate: Int = 48000,
    private val channels: Int = 2
) {
    private val running = AtomicBoolean(false)
    private val client = OkHttpClient.Builder()
        .pingInterval(15, TimeUnit.SECONDS)
        .build()

    @Volatile private var socket: WebSocket? = null
    @Volatile private var channel: SecureChannelKt? = null
    @Volatile private var audioTrack: AudioTrack? = null

    fun start() {
        if (!running.compareAndSet(false, true)) return

        val channelMask = if (channels == 1) {
            AudioFormat.CHANNEL_OUT_MONO
        } else {
            AudioFormat.CHANNEL_OUT_STEREO
        }
        val minBuf = AudioTrack.getMinBufferSize(
            sampleRate,
            channelMask,
            AudioFormat.ENCODING_PCM_16BIT
        ).coerceAtLeast(3840 * 4)

        val attrs = AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_MEDIA)
            .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
            .build()
        val format = AudioFormat.Builder()
            .setSampleRate(sampleRate)
            .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
            .setChannelMask(channelMask)
            .build()

        val builder = AudioTrack.Builder()
            .setAudioAttributes(attrs)
            .setAudioFormat(format)
            .setBufferSizeInBytes(minBuf)
            .setTransferMode(AudioTrack.MODE_STREAM)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            builder.setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY)
        }
        val track = builder.build()
        track.play()
        audioTrack = track

        val req = Request.Builder().url(wsUrl).build()
        socket = client.newWebSocket(req, object : WebSocketListener() {
            override fun onMessage(webSocket: WebSocket, text: String) {
                handleText(webSocket, text)
            }

            override fun onMessage(webSocket: WebSocket, bytes: ByteString) {
                if (!running.get()) return
                val ch = channel ?: return
                val raw = bytes.toByteArray()
                if (raw.size < 4 + 16) return
                val counter = ByteBuffer.wrap(raw, 0, 4).int.toLong() and 0xFFFFFFFFL
                val ct = raw.copyOfRange(4, raw.size)
                try {
                    val pcm = ch.openBytes(counter, ct)
                    audioTrack?.write(pcm, 0, pcm.size)
                } catch (_: Exception) {
                    stop()
                }
            }

            override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                stop()
            }

            override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                stop()
            }
        })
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
                    ws.close(4003, "Bad signature")
                    return
                }

                val myCaps = listOf("audio_stream", "clipboard", "files.v2", "input")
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
                        .put("app_version", "0.7.0")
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
            if (inner.optString("type") == "auth_result" && inner.optBoolean("authenticated", false)) {
                sendEncrypted(
                    ws,
                    ch,
                    JSONObject()
                        .put("type", "stream_open")
                        .put("device_id", deviceId)
                        .put("timestamp", System.currentTimeMillis())
                        .put("stream_kind", "audio_out")
                        .put("sample_rate", sampleRate)
                        .put("channels", channels)
                        .toString()
                )
            }
        } catch (_: Exception) {
            stop()
        }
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
        try { socket?.close(1000, "Audio stopped") } catch (_: Exception) {}
        socket = null
        channel = null
        try {
            audioTrack?.pause()
            audioTrack?.flush()
            audioTrack?.release()
        } catch (_: Exception) {}
        audioTrack = null
    }
}
