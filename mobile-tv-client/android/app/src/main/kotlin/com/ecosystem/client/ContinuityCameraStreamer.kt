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
import android.util.Log
import android.util.Size
import android.view.Surface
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
import kotlin.math.abs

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
    private val requestedWidth: Int = 1280,
    private val requestedHeight: Int = 720,
    private val fps: Int = 25,
    initialFacing: String = "back"
) {
    companion object {
        private const val TAG = "EcosystemCamera"
        private const val MAX_CAPTURE_B64_BYTES = 700_000

        /**
         * One-shot upright still photo / document scan capture via Camera2.
         * Delivers `(jpegBytes, filename)` on a background thread (or `null` on failure).
         */
        @Suppress("MissingPermission")
        fun captureSinglePhoto(
            context: Context,
            mode: String,
            facing: String,
            onResult: (ByteArray?, String) -> Unit
        ) {
            if (ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA)
                != PackageManager.PERMISSION_GRANTED
            ) {
                Log.w(TAG, "captureSinglePhoto denied: CAMERA permission missing")
                onResult(null, "")
                return
            }
            val thread = HandlerThread("ecosystem-one-shot-cam").apply { start() }
            val handler = Handler(thread.looper)
            val finished = AtomicBoolean(false)

            fun finish(
                bytes: ByteArray?,
                filename: String,
                cam: CameraDevice?,
                session: CameraCaptureSession?,
                reader: ImageReader?
            ) {
                if (!finished.compareAndSet(false, true)) return
                try { session?.close() } catch (_: Exception) {}
                try { cam?.close() } catch (_: Exception) {}
                try { reader?.close() } catch (_: Exception) {}
                try { thread.quitSafely() } catch (_: Exception) {}
                onResult(bytes, filename)
            }

            try {
                val manager = context.getSystemService(Context.CAMERA_SERVICE) as CameraManager
                val targetFacing = if (facing == "front") {
                    CameraCharacteristics.LENS_FACING_FRONT
                } else {
                    CameraCharacteristics.LENS_FACING_BACK
                }
                var camId: String? = null
                var sensorRot = 90
                for (id in manager.cameraIdList) {
                    val chars = manager.getCameraCharacteristics(id)
                    if (chars.get(CameraCharacteristics.LENS_FACING) == targetFacing) {
                        camId = id
                        sensorRot = chars.get(CameraCharacteristics.SENSOR_ORIENTATION) ?: 90
                        break
                    }
                }
                val chosenId = camId ?: manager.cameraIdList.firstOrNull()
                if (chosenId == null) {
                    finish(null, "", null, null, null)
                    return
                }
                val chars = manager.getCameraCharacteristics(chosenId)
                val map = chars.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP)
                val jpegSizes = map?.getOutputSizes(ImageFormat.JPEG) ?: emptyArray()
                val chosenSize = jpegSizes.minByOrNull { s ->
                    abs(s.width - 1600) + abs(s.height - 1200)
                } ?: Size(1280, 960)

                val reader = ImageReader.newInstance(chosenSize.width, chosenSize.height, ImageFormat.JPEG, 2)
                var openedCam: CameraDevice? = null
                var activeSession: CameraCaptureSession? = null

                handler.postDelayed({
                    finish(null, "", openedCam, activeSession, reader)
                }, 8000L)

                reader.setOnImageAvailableListener({ r ->
                    val img = r.acquireLatestImage() ?: return@setOnImageAvailableListener
                    try {
                        val buf = img.planes[0].buffer
                        val raw = ByteArray(buf.remaining())
                        buf.get(raw)
                        val processed = processCapturedJpeg(raw, sensorRot, facing == "front", mode)
                        val prefix = if (mode == "document") "Scan" else "Photo"
                        val name = "${prefix}_${System.currentTimeMillis()}.jpg"
                        finish(processed, name, openedCam, activeSession, reader)
                    } catch (e: Exception) {
                        Log.e(TAG, "captureSinglePhoto decode failed: ${e.message}", e)
                        finish(null, "", openedCam, activeSession, reader)
                    } finally {
                        img.close()
                    }
                }, handler)

                manager.openCamera(chosenId, object : CameraDevice.StateCallback() {
                    override fun onOpened(camera: CameraDevice) {
                        openedCam = camera
                        try {
                            @Suppress("DEPRECATION")
                            camera.createCaptureSession(
                                listOf(reader.surface),
                                object : CameraCaptureSession.StateCallback() {
                                    override fun onConfigured(session: CameraCaptureSession) {
                                        activeSession = session
                                        try {
                                            val req = camera.createCaptureRequest(CameraDevice.TEMPLATE_STILL_CAPTURE)
                                            req.addTarget(reader.surface)
                                            req.set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE)
                                            req.set(CaptureRequest.CONTROL_AE_MODE, CaptureRequest.CONTROL_AE_MODE_ON)
                                            req.set(CaptureRequest.JPEG_QUALITY, 85.toByte())
                                            handler.postDelayed({
                                                if (!finished.get()) {
                                                    try {
                                                        session.capture(req.build(), null, handler)
                                                    } catch (e: Exception) {
                                                        finish(null, "", openedCam, activeSession, reader)
                                                    }
                                                }
                                            }, 320L)
                                        } catch (e: Exception) {
                                            finish(null, "", openedCam, activeSession, reader)
                                        }
                                    }

                                    override fun onConfigureFailed(session: CameraCaptureSession) {
                                        finish(null, "", openedCam, session, reader)
                                    }
                                },
                                handler
                            )
                        } catch (e: Exception) {
                            finish(null, "", camera, null, reader)
                        }
                    }

                    override fun onDisconnected(camera: CameraDevice) {
                        finish(null, "", camera, activeSession, reader)
                    }

                    override fun onError(camera: CameraDevice, error: Int) {
                        finish(null, "", camera, activeSession, reader)
                    }
                }, handler)
            } catch (e: Exception) {
                Log.e(TAG, "captureSinglePhoto failed: ${e.message}", e)
                finish(null, "", null, null, null)
            }
        }

        private fun processCapturedJpeg(
            raw: ByteArray,
            rotation: Int,
            mirror: Boolean,
            mode: String
        ): ByteArray {
            val decoded = android.graphics.BitmapFactory.decodeByteArray(raw, 0, raw.size)
                ?: return raw
            val matrix = android.graphics.Matrix()
            if (rotation != 0) matrix.postRotate(rotation.toFloat())
            if (mirror) matrix.postScale(-1f, 1f)
            val upright = android.graphics.Bitmap.createBitmap(
                decoded, 0, 0, decoded.width, decoded.height, matrix, true
            )
            val maxDim = 1440
            val scaled = if (upright.width > maxDim || upright.height > maxDim) {
                val s = maxDim.toFloat() / maxOf(upright.width, upright.height)
                android.graphics.Bitmap.createScaledBitmap(
                    upright,
                    (upright.width * s).toInt().coerceAtLeast(1),
                    (upright.height * s).toInt().coerceAtLeast(1),
                    true
                )
            } else {
                upright
            }
            val finalBmp = if (mode == "document") {
                val out = android.graphics.Bitmap.createBitmap(
                    scaled.width, scaled.height, android.graphics.Bitmap.Config.ARGB_8888
                )
                val canvas = android.graphics.Canvas(out)
                val paint = android.graphics.Paint()
                val cm = android.graphics.ColorMatrix().apply {
                    setSaturation(0.15f)
                    val contrast = 1.45f
                    val translate = (-0.5f * contrast + 0.5f) * 255f + 16f
                    postConcat(
                        android.graphics.ColorMatrix(
                            floatArrayOf(
                                contrast, 0f, 0f, 0f, translate,
                                0f, contrast, 0f, 0f, translate,
                                0f, 0f, contrast, 0f, translate,
                                0f, 0f, 0f, 1f, 0f
                            )
                        )
                    )
                }
                paint.colorFilter = android.graphics.ColorMatrixColorFilter(cm)
                canvas.drawBitmap(scaled, 0f, 0f, paint)
                out
            } else {
                scaled
            }

            var quality = 82
            var outBytes: ByteArray
            do {
                val baos = ByteArrayOutputStream()
                finalBmp.compress(android.graphics.Bitmap.CompressFormat.JPEG, quality, baos)
                outBytes = baos.toByteArray()
                quality -= 10
            } while (outBytes.size * 4 / 3 > MAX_CAPTURE_B64_BYTES && quality >= 40)
            return outBytes
        }
    }

    private val running = AtomicBoolean(false)
    private val streamReady = AtomicBoolean(false)
    private val client = OkHttpClient.Builder()
        .pingInterval(15, TimeUnit.SECONDS)
        .build()

    @Volatile private var facing: String = initialFacing
    @Volatile private var chosenWidth: Int = requestedWidth
    @Volatile private var chosenHeight: Int = requestedHeight
    @Volatile private var socket: WebSocket? = null
    @Volatile private var channel: SecureChannelKt? = null
    @Volatile private var cameraDevice: CameraDevice? = null
    @Volatile private var captureSession: CameraCaptureSession? = null
    @Volatile private var imageReader: ImageReader? = null
    @Volatile private var previewSurface: Surface? = null
    @Volatile var statusText: String = "idle"
        private set
    @Volatile var lastError: String? = null
        private set
    private var bgThread: HandlerThread? = null
    private var bgHandler: Handler? = null
    private var lastFrameMs: Long = 0L
    @Volatile private var sentFrames: Long = 0L

    fun isRunning(): Boolean = running.get()

    fun getSentFrames(): Long = sentFrames

    fun getFacing(): String = facing

    fun getResolution(): Pair<Int, Int> = Pair(chosenWidth, chosenHeight)

    fun attachPreviewSurface(surface: Surface?) {
        val validSurface = if (surface != null && surface.isValid) surface else null
        previewSurface = validSurface
        if (running.get() && streamReady.get()) {
            bgHandler?.post {
                val cam = cameraDevice ?: return@post
                val reader = imageReader ?: return@post
                configureCaptureSession(cam, reader, validSurface)
            }
        }
    }

    fun start(): Boolean {
        if (ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA)
            != PackageManager.PERMISSION_GRANTED
        ) {
            lastError = "Camera permission not granted"
            statusText = "error"
            Log.w(TAG, "Cannot start Continuity Camera: CAMERA permission not granted")
            return false
        }
        if (!running.compareAndSet(false, true)) return true

        sentFrames = 0L
        lastError = null
        statusText = "connecting"
        val thread = HandlerThread("ecosystem-continuity-camera").apply { start() }
        bgThread = thread
        bgHandler = Handler(thread.looper)

        Log.i(TAG, "Connecting encrypted camera stream to $wsUrl (facing=$facing)")
        val req = Request.Builder().url(wsUrl).build()
        socket = client.newWebSocket(req, object : WebSocketListener() {
            override fun onMessage(webSocket: WebSocket, text: String) {
                handleText(webSocket, text)
            }

            override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                lastError = t.message ?: "WebSocket connection failed"
                statusText = "error"
                Log.e(TAG, "Camera WebSocket failure: ${t.message}", t)
                stop()
            }

            override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                Log.i(TAG, "Camera WebSocket closed ($code): $reason")
                stop()
            }
        })
        return true
    }

    fun switchLens() {
        facing = if (facing == "front") "back" else "front"
        Log.i(TAG, "Switching Continuity Camera lens to $facing")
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
                    Log.e(TAG, "Unpinned server identity for $serverId")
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
                    Log.e(TAG, "Bad server handshake signature")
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
                        .put("app_version", "0.9.0")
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
                        val (rot, mirror) = querySensorOrientation(facing)
                        Log.i(TAG, "Authenticated camera socket; sending stream_open(camera_in, rot=$rot, mirror=$mirror)")
                        sendEncrypted(
                            ws,
                            ch,
                            JSONObject()
                                .put("type", "stream_open")
                                .put("device_id", deviceId)
                                .put("timestamp", System.currentTimeMillis())
                                .put("stream_kind", "camera_in")
                                .put("width", requestedWidth)
                                .put("height", requestedHeight)
                                .put("fps", fps)
                                .put("rotation", rot)
                                .put("mirror", mirror)
                                .toString()
                        )
                    } else {
                        lastError = "Auth rejected: ${inner.optString("reason")}"
                        statusText = "error"
                        Log.e(TAG, "Camera auth rejected: ${inner.optString("reason")}")
                        stop()
                    }
                }
                "ack" -> {
                    if (inner.optString("status") == "ok" && streamReady.compareAndSet(false, true)) {
                        Log.i(TAG, "PC accepted camera_in stream; opening Camera2 device")
                        bgHandler?.post { openCamera() }
                    }
                }
            }
        } catch (e: Exception) {
            lastError = e.message ?: "Camera control error"
            statusText = "error"
            Log.e(TAG, "Camera control error: ${e.message}", e)
            stop()
        }
    }

    private fun querySensorOrientation(lensFacing: String): Pair<Int, Boolean> {
        return try {
            val manager = context.getSystemService(Context.CAMERA_SERVICE) as CameraManager
            val targetFacing = if (lensFacing == "front") {
                CameraCharacteristics.LENS_FACING_FRONT
            } else {
                CameraCharacteristics.LENS_FACING_BACK
            }
            for (id in manager.cameraIdList) {
                val chars = manager.getCameraCharacteristics(id)
                if (chars.get(CameraCharacteristics.LENS_FACING) == targetFacing) {
                    val rot = chars.get(CameraCharacteristics.SENSOR_ORIENTATION) ?: 90
                    return Pair(rot, lensFacing == "front")
                }
            }
            Pair(90, lensFacing == "front")
        } catch (_: Exception) {
            Pair(90, lensFacing == "front")
        }
    }

    private fun pickBestSize(manager: CameraManager, camId: String): Size {
        return try {
            val chars = manager.getCameraCharacteristics(camId)
            val map = chars.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP)
            val sizes = map?.getOutputSizes(ImageFormat.YUV_420_888) ?: emptyArray()
            if (sizes.isEmpty()) return Size(640, 480)
            sizes.minByOrNull { s ->
                abs(s.width - requestedWidth) + abs(s.height - requestedHeight)
            } ?: Size(640, 480)
        } catch (_: Exception) {
            Size(640, 480)
        }
    }

    private fun configureCaptureSession(
        camera: CameraDevice,
        reader: ImageReader,
        extraPreviewSurface: Surface?
    ) {
        if (!running.get()) return
        try {
            captureSession?.close()
        } catch (_: Exception) {}
        captureSession = null

        val targets = mutableListOf<Surface>(reader.surface)
        if (extraPreviewSurface != null && extraPreviewSurface.isValid) {
            targets.add(extraPreviewSurface)
        }
        try {
            @Suppress("DEPRECATION")
            camera.createCaptureSession(
                targets,
                object : CameraCaptureSession.StateCallback() {
                    override fun onConfigured(session: CameraCaptureSession) {
                        if (!running.get()) {
                            try { session.close() } catch (_: Exception) {}
                            return
                        }
                        captureSession = session
                        try {
                            val reqBuilder = camera.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW)
                            reqBuilder.addTarget(reader.surface)
                            if (extraPreviewSurface != null && extraPreviewSurface.isValid) {
                                reqBuilder.addTarget(extraPreviewSurface)
                            }
                            reqBuilder.set(
                                CaptureRequest.CONTROL_AF_MODE,
                                CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_VIDEO
                            )
                            session.setRepeatingRequest(reqBuilder.build(), null, bgHandler)
                            statusText = "streaming"
                            lastError = null
                            Log.i(
                                TAG,
                                "Continuity Camera capture session ACTIVE (preview=${extraPreviewSurface != null})"
                            )
                        } catch (e: Exception) {
                            lastError = e.message ?: "setRepeatingRequest failed"
                            statusText = "error"
                            Log.e(TAG, "setRepeatingRequest failed: ${e.message}", e)
                        }
                    }

                    override fun onConfigureFailed(session: CameraCaptureSession) {
                        if (extraPreviewSurface != null) {
                            Log.w(TAG, "Capture session failed with preview surface; retrying stream-only")
                            configureCaptureSession(camera, reader, null)
                        } else {
                            lastError = "Camera capture session configure failed"
                            statusText = "error"
                            Log.e(TAG, "Camera capture session configure failed")
                            stop()
                        }
                    }
                },
                bgHandler
            )
        } catch (e: Exception) {
            lastError = e.message ?: "createCaptureSession failed"
            statusText = "error"
            Log.e(TAG, "createCaptureSession failed: ${e.message}", e)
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
            val camId = chosenId ?: manager.cameraIdList.firstOrNull() ?: run {
                lastError = "No camera found on device"
                statusText = "error"
                Log.e(TAG, "No camera found on device")
                return
            }

            val best = pickBestSize(manager, camId)
            chosenWidth = best.width
            chosenHeight = best.height
            Log.i(TAG, "Opening camera id=$camId facing=$facing size=${chosenWidth}x${chosenHeight}")

            val reader = ImageReader.newInstance(chosenWidth, chosenHeight, ImageFormat.YUV_420_888, 2)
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
                    Log.i(TAG, "Camera2 device opened; configuring capture session")
                    cameraDevice = camera
                    configureCaptureSession(camera, reader, previewSurface)
                }

                override fun onDisconnected(camera: CameraDevice) {
                    lastError = "Camera disconnected"
                    statusText = "error"
                    Log.w(TAG, "Camera2 disconnected")
                    camera.close()
                    stop()
                }

                override fun onError(camera: CameraDevice, error: Int) {
                    lastError = "Camera error code=$error"
                    statusText = "error"
                    Log.e(TAG, "Camera2 error code=$error")
                    camera.close()
                    stop()
                }
            }, bgHandler)
        } catch (e: Exception) {
            lastError = e.message ?: "openCamera failed"
            statusText = "error"
            Log.e(TAG, "openCamera failed: ${e.message}", e)
            stop()
        }
    }

    private fun onCameraFrame(image: Image) {
        if (!running.get() || !streamReady.get()) return
        val ws = socket ?: return
        val ch = channel ?: return

        val now = System.currentTimeMillis()
        val minIntervalMs = (1000L / fps.coerceIn(5, 30))
        if (now - lastFrameMs < minIntervalMs) return
        if (ws.queueSize() > 512 * 1024L) return
        lastFrameMs = now

        val jpeg = yuv420ToJpeg(image, 74) ?: return
        if (jpeg.size > 512 * 1024) return

        try {
            val (counter, ct) = ch.sealBytes(jpeg)
            val buf = ByteBuffer.allocate(4 + ct.size)
            buf.putInt(counter.toInt())
            buf.put(ct)
            ws.send(ByteString.of(*buf.array()))
            sentFrames += 1
            if (sentFrames == 1L) {
                Log.i(TAG, "First encrypted Continuity Camera frame sent (${jpeg.size} bytes)")
            }
        } catch (e: Exception) {
            Log.e(TAG, "Frame send failed: ${e.message}", e)
            stop()
        }
    }

    private fun yuv420ToJpeg(image: Image, quality: Int): ByteArray? {
        return try {
            val w = image.width
            val h = image.height
            val yPlane = image.planes[0]
            val uPlane = image.planes[1]
            val vPlane = image.planes[2]

            val nv21 = ByteArray(w * h * 3 / 2)
            val yBuf = yPlane.buffer
            val yRowStride = yPlane.rowStride
            val yPixelStride = yPlane.pixelStride
            val yLimit = yBuf.limit()
            var pos = 0
            for (row in 0 until h) {
                val rowStart = row * yRowStride
                if (yPixelStride == 1 && rowStart + w <= yLimit) {
                    yBuf.position(rowStart)
                    yBuf.get(nv21, pos, w)
                    pos += w
                } else {
                    for (col in 0 until w) {
                        val idx = (rowStart + col * yPixelStride).coerceAtMost(yLimit - 1)
                        nv21[pos++] = yBuf.get(idx)
                    }
                }
            }

            val uBuf = uPlane.buffer
            val vBuf = vPlane.buffer
            val uRowStride = uPlane.rowStride
            val vRowStride = vPlane.rowStride
            val uPixelStride = uPlane.pixelStride
            val vPixelStride = vPlane.pixelStride
            val uLimit = uBuf.limit()
            val vLimit = vBuf.limit()
            val halfH = h / 2
            val halfW = w / 2
            for (row in 0 until halfH) {
                val uRow = row * uRowStride
                val vRow = row * vRowStride
                for (col in 0 until halfW) {
                    val vIdx = (vRow + col * vPixelStride).coerceAtMost(vLimit - 1)
                    val uIdx = (uRow + col * uPixelStride).coerceAtMost(uLimit - 1)
                    nv21[pos++] = vBuf.get(vIdx)
                    nv21[pos++] = uBuf.get(uIdx)
                }
            }

            val yuv = YuvImage(nv21, ImageFormat.NV21, w, h, null)
            val out = ByteArrayOutputStream()
            if (!yuv.compressToJpeg(Rect(0, 0, w, h), quality, out)) return null
            out.toByteArray()
        } catch (e: Exception) {
            Log.e(TAG, "yuv420ToJpeg failed: ${e.message}", e)
            null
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
        if (statusText != "error") {
            statusText = "stopped"
        }
        closeCameraOnly()
        try { socket?.close(1000, "Camera stopped") } catch (_: Exception) {}
        socket = null
        channel = null
        try { bgThread?.quitSafely() } catch (_: Exception) {}
        bgThread = null
        bgHandler = null
        Log.i(TAG, "Continuity Camera stopped (total frames sent=$sentFrames)")
    }
}
