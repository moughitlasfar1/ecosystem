package com.ecosystem.client

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.graphics.ImageFormat
import android.graphics.Rect
import android.graphics.YuvImage
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.hardware.camera2.CaptureRequest
import android.media.Image
import android.media.ImageReader
import android.os.Handler
import android.os.HandlerThread
import androidx.core.content.ContextCompat
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okio.ByteString
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.nio.ByteBuffer
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Continuity Camera wireless webcam streamer (Android Camera2 -> encrypted MJPEG -> Linux v4l2loopback).
 *
 * Opens a dedicated mutual-auth AEAD WebSocket to the PC Hub `:8900`, sends
 * `stream_open { stream_kind: "camera_in" }`, and streams ChaCha20-Poly1305 sealed JPEG frames.
 */
class ContinuityCameraStreamer(
    private val context: Context,
    private val wsUrl: String,
    private val deviceId: String,
    private val securityStore: DeviceSecurityStore,
    private val width: Int = 1280,
    private val height: Int = 720,
    private val fps: Int = 25,
    initialFacing: String = "back"
) {
    private val running = AtomicBoolean(false)
    private val streamReady = AtomicBoolean(false)
    private val client = OkHttpClient.Builder()
        .pingInterval(15, TimeUnit.SECONDS)
        .build()

    @Volatile private var facing: String = initialFacing
    @Volatile private var socket: WebSocket? = null
    @Volatile private var channel: SecureChannelKt? = null
    @Volatile private var cameraDevice: CameraDevice? = null
    @Volatile private var captureSession: CameraCaptureSession? = null
    @Volatile private var imageReader: ImageReader? = null
    private var bgThread: HandlerThread? = null
    private var bgHandler: Handler? = null
    private var lastFrameMs: Long = 0L

    fun isRunning(): Boolean = running.get()

    fun start(): Boolean {
        if (ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA)
            != PackageManager.PERMISSION_GRANTED
        ) {
            return false
        }
        if (!running.compareAndSet(false, true)) return true

        val thread = HandlerThread("ecosystem-continuity-camera").apply { start() }
        bgThread = thread
        bgHandler = Handler(thread.looper)

        val req = Request.Builder().url(wsUrl).build()
        socket = client.newWebSocket(req, object : WebSocketListener() {
            override fun onMessage(webSocket: WebSocket, text: String) {
                handleText(webSocket, text)
            }

            override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                stop()
            }

            override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                stop()
            }
        })
        return true
    }

    fun switchLens() {
        facing = if (facing == "front") "back" else "front"
        if (running.get() && streamReady.get()) {
            bgHandler?.post {
                closeCameraOnly()
                openCamera()
            }
        }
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

                val pinned = securityStore.getPinnedServerKey(serverId)
                if (pinned == null || !CryptoPrimitives.constantTimeEquals(pinned, srvPubB64)) {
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

                val myCaps = listOf("camera_stream", "clipboard", "files.v2", "input")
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
                sendEncrypted(
                    ws,
                    ch,
                    JSONObject()
                        .put("type", "auth_response")
                        .put("device_id", deviceId)
                        .put("timestamp", System.currentTimeMillis())
                        .put("signature", sig)
                        .toString()
                )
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
                                .put("stream_kind", "camera_in")
                                .put("width", width)
                                .put("height", height)
                                .put("fps", fps)
                                .toString()
                        )
                    } else {
                        stop()
                    }
                }
                "ack" -> {
                    if (inner.optString("status") == "ok" && streamReady.compareAndSet(false, true)) {
                        bgHandler?.post { openCamera() }
                    }
                }
            }
        } catch (_: Exception) {
            stop()
        }
    }

    @SuppressLint("MissingPermission")
    private fun openCamera() {
        if (!running.get()) return
        try {
            val manager = context.getSystemService(Context.CAMERA_SERVICE) as CameraManager
            val targetFacing = if (facing == "front") {
                CameraCharacteristics.LENS_FACING_FRONT
            } else {
                CameraCharacteristics.LENS_FACING_BACK
            }
            var chosenId: String? = null
            for (id in manager.cameraIdList) {
                val chars = manager.getCameraCharacteristics(id)
                if (chars.get(CameraCharacteristics.LENS_FACING) == targetFacing) {
                    chosenId = id
                    break
                }
            }
            val camId = chosenId ?: manager.cameraIdList.firstOrNull() ?: return

            val reader = ImageReader.newInstance(width, height, ImageFormat.YUV_420_888, 2)
            reader.setOnImageAvailableListener({ r ->
                val img = r.acquireLatestImage() ?: return@setOnImageAvailableListener
                try {
                    onCameraFrame(img)
                } finally {
                    img.close()
                }
            }, bgHandler)
            imageReader = reader

            manager.openCamera(camId, object : CameraDevice.StateCallback() {
                override fun onOpened(camera: CameraDevice) {
                    if (!running.get()) {
                        camera.close()
                        return
                    }
                    cameraDevice = camera
                    try {
                        @Suppress("DEPRECATION")
                        camera.createCaptureSession(
                            listOf(reader.surface),
                            object : CameraCaptureSession.StateCallback() {
                                override fun onConfigured(session: CameraCaptureSession) {
                                    if (!running.get()) return
                                    captureSession = session
                                    try {
                                        val reqBuilder = camera.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW)
                                        reqBuilder.addTarget(reader.surface)
                                        reqBuilder.set(
                                            CaptureRequest.CONTROL_AF_MODE,
                                            CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_VIDEO
                                        )
                                        session.setRepeatingRequest(reqBuilder.build(), null, bgHandler)
                                    } catch (_: Exception) {
                                    }
                                }

                                override fun onConfigureFailed(session: CameraCaptureSession) {
                                    stop()
                                }
                            },
                            bgHandler
                        )
                    } catch (_: Exception) {
                        stop()
                    }
                }

                override fun onDisconnected(camera: CameraDevice) {
                    camera.close()
                    stop()
                }

                override fun onError(camera: CameraDevice, error: Int) {
                    camera.close()
                    stop()
                }
            }, bgHandler)
        } catch (_: Exception) {
            stop()
        }
    }

    private fun onCameraFrame(image: Image) {
        if (!running.get() || !streamReady.get()) return
        val ws = socket ?: return
        val ch = channel ?: return

        // Throttle to configured FPS and drop if socket queue backs up
        val now = System.currentTimeMillis()
        val minIntervalMs = (1000L / fps.coerceIn(5, 30))
        if (now - lastFrameMs < minIntervalMs) return
        if (ws.queueSize() > 512 * 1024L) return
        lastFrameMs = now

        val jpeg = yuv420ToJpeg(image, 76) ?: return
        if (jpeg.size > 512 * 1024) return

        try {
            val (counter, ct) = ch.sealBytes(jpeg)
            val buf = ByteBuffer.allocate(4 + ct.size)
            buf.putInt(counter.toInt())
            buf.put(ct)
            ws.send(ByteString.of(*buf.array()))
        } catch (_: Exception) {
            stop()
        }
    }

    private fun yuv420ToJpeg(image: Image, quality: Int): ByteArray? {
        val w = image.width
        val h = image.height
        val yPlane = image.planes[0]
        val uPlane = image.planes[1]
        val vPlane = image.planes[2]

        val nv21 = ByteArray(w * h * 3 / 2)
        val yBuf = yPlane.buffer
        val yRowStride = yPlane.rowStride
        var pos = 0
        for (row in 0 until h) {
            yBuf.position(row * yRowStride)
            yBuf.get(nv21, pos, w)
            pos += w
        }

        val uBuf = uPlane.buffer
        val vBuf = vPlane.buffer
        val chromaRowStride = vPlane.rowStride
        val chromaPixelStride = vPlane.pixelStride
        val halfH = h / 2
        val halfW = w / 2
        for (row in 0 until halfH) {
            for (col in 0 until halfW) {
                val offset = row * chromaRowStride + col * chromaPixelStride
                nv21[pos++] = vBuf.get(offset)
                nv21[pos++] = uBuf.get(offset)
            }
        }

        val yuv = YuvImage(nv21, ImageFormat.NV21, w, h, null)
        val out = ByteArrayOutputStream()
        if (!yuv.compressToJpeg(Rect(0, 0, w, h), quality, out)) return null
        return out.toByteArray()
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

    private fun closeCameraOnly() {
        try { captureSession?.close() } catch (_: Exception) {}
        captureSession = null
        try { cameraDevice?.close() } catch (_: Exception) {}
        cameraDevice = null
        try { imageReader?.close() } catch (_: Exception) {}
        imageReader = null
    }

    fun stop() {
        if (!running.compareAndSet(true, false)) return
        streamReady.set(false)
        closeCameraOnly()
        try { socket?.close(1000, "Camera stopped") } catch (_: Exception) {}
        socket = null
        channel = null
        try { bgThread?.quitSafely() } catch (_: Exception) {}
        bgThread = null
        bgHandler = null
    }
}
