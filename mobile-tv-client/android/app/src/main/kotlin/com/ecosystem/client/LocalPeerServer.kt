package com.ecosystem.client

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.media.AudioManager
import android.media.MediaScannerConnection
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.os.Build
import android.os.Environment
import android.os.Handler
import android.os.Looper
import android.view.KeyEvent
import android.widget.Toast
import org.json.JSONArray
import org.json.JSONObject
import java.io.BufferedInputStream
import java.io.BufferedOutputStream
import java.io.File
import java.io.FileOutputStream
import java.io.InputStream
import java.io.OutputStream
import java.io.PrintWriter
import java.net.Inet4Address
import java.net.NetworkInterface
import java.net.ServerSocket
import java.net.Socket
import java.net.URLDecoder
import java.security.MessageDigest
import java.util.Base64
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.Executors

/**
 * Hardened Decentralized LAN Peer Server running inside `EcosystemClipboardService` on Android TV.
 *
 * Security controls:
 * - Real RFC 8032 Ed25519 identity keypair + SHA-256 fingerprint (`DeviceSecurityStore`)
 * - Rejects browser `Origin` headers (HTTP 403) on both `:8900` WebSocket and `:8901` HTTP
 * - Sends per-connection 32-byte random challenge nonce; gates ALL input/app/clipboard/cast events
 *   behind verified Ed25519 `auth_response` or PIN + proof-of-possession `pair_request`
 * - Enforces constant-time 6-digit PIN with 5-attempt lockout, automatic PIN rotation & 30s cooldown
 * - Gates `:8901` `/upload` & `/files` with per-session Bearer tokens, 512 MiB cap, and atomic no-overwrite
 * - Authenticates to loopback `FastInputDaemon` with shared per-device token (`auth <token>`)
 */
class LocalPeerServer(
    private val context: Context,
    private val deviceId: String,
    private val security: DeviceSecurityStore,
    private val deviceType: String = "tv"
) {
    companion object {
        const val WS_PORT = 8900
        const val HTTP_PORT = 8901
        private const val WS_MAGIC = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
        private const val FAST_INPUT_TCP_PORT = 8905
        private const val MAX_UPLOAD_BYTES = 512L * 1024L * 1024L

        private val KEY_MAP = mapOf(
            "DpadUp" to 19,
            "DpadDown" to 20,
            "DpadLeft" to 21,
            "DpadRight" to 22,
            "DpadCenter" to 23,
            "Back" to 4,
            "Home" to 3,
            "Recents" to 187,
            "AppSwitch" to 187,
            "Menu" to 82,
            "Voice" to 231,
            "Search" to 84,
            "VolumeUp" to 24,
            "VolumeDown" to 25,
            "VolumeMute" to 164,
            "ChannelUp" to 166,
            "ChannelDown" to 167,
            "MediaPlayPause" to 85,
            "MediaPlay" to 126,
            "MediaPause" to 127,
            "MediaStop" to 86,
            "MediaRewind" to 89,
            "MediaFastForward" to 90,
            "MediaNext" to 87,
            "MediaPrev" to 88,
            "Info" to 165,
            "TvInput" to 178,
            "Power" to 26,
            "WakeUp" to 224,
            "Return" to 66,
            "Backspace" to 67,
            "Num0" to 7,
            "Num1" to 8,
            "Num2" to 9,
            "Num3" to 10,
            "Num4" to 11,
            "Num5" to 12,
            "Num6" to 13,
            "Num7" to 14,
            "Num8" to 15,
            "Num9" to 16
        )
    }

    private class ConnectionSession(
        val serverNonce: ByteArray,
        var ephemeral: EphemeralKeypairKt?
    ) {
        var channel: SecureChannelKt? = null
        var authenticatedDeviceId: String? = null
        var sessionToken: String? = null
    }

    private val executor = Executors.newCachedThreadPool()
    private val mainHandler = Handler(Looper.getMainLooper())
    private val clients = CopyOnWriteArrayList<Socket>()

    @Volatile
    private var running = false
    private var wsServerSocket: ServerSocket? = null
    private var httpServerSocket: ServerSocket? = null

    private var nsdManager: NsdManager? = null
    private var registrationListener: NsdManager.RegistrationListener? = null

    private val fastLock = Any()
    private var fastSocket: Socket? = null
    private var fastWriter: PrintWriter? = null

    fun start() {
        if (running) return
        running = true
        persistFastInputTokenFile()
        executor.execute { runWsServer() }
        executor.execute { runHttpFileServer() }
        registerMdns()
    }

    fun stop() {
        running = false
        unregisterMdns()
        try { wsServerSocket?.close() } catch (_: Exception) {}
        try { httpServerSocket?.close() } catch (_: Exception) {}
        synchronized(fastLock) {
            try { fastSocket?.close() } catch (_: Exception) {}
            fastSocket = null
            fastWriter = null
        }
        for (c in clients) {
            try { c.close() } catch (_: Exception) {}
        }
        clients.clear()
    }

    private fun persistFastInputTokenFile() {
        try {
            val token = security.getOrCreateFastInputToken()
            val file = File(context.filesDir, "fast_input.token")
            file.writeText("$token\n", Charsets.UTF_8)
            file.setReadable(false, false)
            file.setReadable(true, true)
            file.setWritable(false, false)
            file.setWritable(true, true)
        } catch (_: Exception) {
        }
    }

    private fun registerMdns() {
        try {
            val mgr = context.getSystemService(Context.NSD_SERVICE) as NsdManager
            nsdManager = mgr
            val serviceInfo = NsdServiceInfo().apply {
                serviceName = Build.MODEL.ifBlank { "Ecosystem-TV" }
                serviceType = "_ecosystem._tcp."
                port = WS_PORT
                setAttribute("device_id", deviceId)
                setAttribute("device_type", deviceType)
                setAttribute("fingerprint", security.fingerprint())
                setAttribute("protocol", "2")
            }
            val listener = object : NsdManager.RegistrationListener {
                override fun onServiceRegistered(info: NsdServiceInfo?) {}
                override fun onRegistrationFailed(info: NsdServiceInfo?, errorCode: Int) {}
                override fun onServiceUnregistered(info: NsdServiceInfo?) {}
                override fun onUnregistrationFailed(info: NsdServiceInfo?, errorCode: Int) {}
            }
            registrationListener = listener
            mgr.registerService(serviceInfo, NsdManager.PROTOCOL_DNS_SD, listener)
        } catch (_: Exception) {
        }
    }

    private fun unregisterMdns() {
        try {
            registrationListener?.let { nsdManager?.unregisterService(it) }
        } catch (_: Exception) {
        }
        registrationListener = null
    }

    private fun runWsServer() {
        try {
            val server = ServerSocket(WS_PORT)
            wsServerSocket = server
            while (running) {
                val client = server.accept()
                client.tcpNoDelay = true
                executor.execute { handleWsClient(client) }
            }
        } catch (_: Exception) {
        }
    }

    private fun handleWsClient(socket: Socket) {
        val eph = EphemeralKeypairKt.generate()
        val session = ConnectionSession(CryptoPrimitives.generateNonce(), eph)
        try {
            val input = BufferedInputStream(socket.getInputStream())
            val output = BufferedOutputStream(socket.getOutputStream())
            val headers = readHttpHeaders(input) ?: run {
                socket.close()
                return
            }

            // Reject browser-originated WebSocket upgrades (native clients do not send Origin)
            if (headers.containsKey("origin")) {
                sendHttpResponse(output, 403, "text/plain", "Browser Origin not permitted")
                socket.close()
                return
            }

            val wsKey = headers["sec-websocket-key"] ?: run {
                sendHttpResponse(output, 400, "text/plain", "Missing Sec-WebSocket-Key")
                socket.close()
                return
            }

            val accept = computeWsAccept(wsKey)
            val handshake = "HTTP/1.1 101 Switching Protocols\r\n" +
                "Upgrade: websocket\r\n" +
                "Connection: Upgrade\r\n" +
                "Sec-WebSocket-Accept: $accept\r\n\r\n"
            output.write(handshake.toByteArray(Charsets.US_ASCII))
            output.flush()

            clients.add(socket)

            // 1) Announce device metadata with real SHA-256 fingerprint
            val beacon = JSONObject()
                .put("type", "discovery_beacon")
                .put("device_id", deviceId)
                .put("timestamp", System.currentTimeMillis())
                .put("device_name", Build.MODEL.ifBlank { "Android TV" })
                .put("device_type", deviceType)
                .put("ip", getLocalIpv4())
                .put("port", WS_PORT)
                .put("fingerprint", security.fingerprint())
                .toString()
            writeWsText(output, beacon)

            // 2) Mutual-auth challenge with ephemeral X25519 pubkey & server Ed25519 signature
            val srvSig = security.signServerHandshake(deviceId, session.serverNonce, eph.publicBytes)
            val challenge = JSONObject()
                .put("type", "auth_challenge")
                .put("device_id", deviceId)
                .put("timestamp", System.currentTimeMillis())
                .put("nonce", CryptoPrimitives.encodeBase64(session.serverNonce))
                .put("ephemeral_pubkey", eph.publicBase64())
                .put("server_pubkey", security.publicKeyBase64())
                .put("server_signature", srvSig)
                .toString()
            writeWsText(output, challenge)

            while (running && !socket.isClosed) {
                val frame = readWsFrame(input) ?: break
                when (frame.first) {
                    0x1 -> {
                        val text = String(frame.second, Charsets.UTF_8)
                        val outer = try {
                            JSONObject(text)
                        } catch (_: Exception) {
                            continue
                        }

                        // Phase A: Require X25519 key_exchange before accepting any auth/input frame
                        val activeCh = session.channel
                        if (activeCh == null) {
                            if (outer.optString("type") == "key_exchange") {
                                val peerEph = CryptoPrimitives.decodeBase64(outer.optString("ephemeral_pubkey", ""))
                                val cliNonce = CryptoPrimitives.decodeBase64(outer.optString("client_nonce", ""))
                                val myEph = session.ephemeral
                                session.ephemeral = null
                                if (peerEph == null || peerEph.size != 32 || cliNonce == null || cliNonce.size != 32 || myEph == null) {
                                    break
                                }
                                session.channel = myEph.deriveChannel(
                                    isServer = true,
                                    serverDeviceId = deviceId,
                                    serverEd25519Pub = security.publicKeyBytes(),
                                    serverNonce = session.serverNonce,
                                    clientNonce = cliNonce,
                                    peerEphemeralPub = peerEph
                                )
                            } else if (outer.has("seq")) {
                                val errAck = JSONObject()
                                    .put("type", "ack")
                                    .put("device_id", deviceId)
                                    .put("timestamp", System.currentTimeMillis())
                                    .put("ack_seq", outer.optLong("seq"))
                                    .put("status", "error")
                                    .put("error", "encryption_required")
                                    .toString()
                                writeWsText(output, errAck)
                            }
                            continue
                        }

                        // Phase B: Encrypted AEAD channel active — reject any unencrypted frame
                        if (outer.optString("type") != "encrypted_frame") {
                            break
                        }
                        val counter = outer.optLong("counter", -1L)
                        val ciphertext = outer.optString("ciphertext", "")
                        val decrypted = try {
                            activeCh.decryptText(counter, ciphertext)
                        } catch (_: Exception) {
                            break
                        }

                        val reply = handleIncomingMessage(decrypted, session, activeCh.channelBinding)
                        if (reply != null) {
                            val (encCounter, encCt) = activeCh.encryptText(reply)
                            val wrapped = JSONObject()
                                .put("type", "encrypted_frame")
                                .put("device_id", deviceId)
                                .put("timestamp", System.currentTimeMillis())
                                .put("counter", encCounter)
                                .put("ciphertext", encCt)
                                .toString()
                            writeWsText(output, wrapped)
                        }
                    }
                    0x8 -> break // Close
                    0x9 -> writeWsFrame(output, 0xA, frame.second) // Ping -> Pong
                }
            }
        } catch (_: Exception) {
        } finally {
            security.policy.revokeSessionToken(session.sessionToken)
            clients.remove(socket)
            try { socket.close() } catch (_: Exception) {}
        }
    }

    private fun handleIncomingMessage(
        raw: String,
        session: ConnectionSession,
        channelBinding: ByteArray
    ): String? {
        val obj = try {
            JSONObject(raw)
        } catch (_: Exception) {
            return null
        }

        val type = obj.optString("type")
        val sourceDeviceId = obj.optString("device_id", "")

        when (type) {
            "auth_response" -> {
                val sig = obj.optString("signature", "")
                val ok = sourceDeviceId.isNotBlank() &&
                    security.policy.verifyTrustedPeer(sourceDeviceId, channelBinding, sig)
                return if (ok) {
                    security.policy.revokeSessionToken(session.sessionToken)
                    val token = security.policy.issueSessionToken(sourceDeviceId)
                    session.authenticatedDeviceId = sourceDeviceId
                    session.sessionToken = token
                    JSONObject()
                        .put("type", "auth_result")
                        .put("device_id", deviceId)
                        .put("timestamp", System.currentTimeMillis())
                        .put("authenticated", true)
                        .put("session_token", token)
                        .toString()
                } else {
                    JSONObject()
                        .put("type", "auth_result")
                        .put("device_id", deviceId)
                        .put("timestamp", System.currentTimeMillis())
                        .put("authenticated", false)
                        .put("reason", "Ed25519 authentication failed or peer not paired")
                        .toString()
                }
            }

            "pair_request" -> {
                val pin = obj.optString("pin", "")
                val pubKey = obj.optString("public_key", "")
                val sig = obj.optString("signature", "")
                val err = if (sourceDeviceId.isBlank()) {
                    "Missing device_id"
                } else {
                    security.verifyAndPair(pin, sourceDeviceId, pubKey, sig, channelBinding)
                }

                return if (err == null) {
                    security.policy.revokeSessionToken(session.sessionToken)
                    val token = security.policy.issueSessionToken(sourceDeviceId)
                    session.authenticatedDeviceId = sourceDeviceId
                    session.sessionToken = token
                    JSONObject()
                        .put("type", "pair_response")
                        .put("device_id", deviceId)
                        .put("timestamp", System.currentTimeMillis())
                        .put("accepted", true)
                        .put("public_key", security.publicKeyBase64())
                        .put("session_token", token)
                        .toString()
                } else {
                    JSONObject()
                        .put("type", "pair_response")
                        .put("device_id", deviceId)
                        .put("timestamp", System.currentTimeMillis())
                        .put("accepted", false)
                        .put("reason", err)
                        .toString()
                }
            }

            "discovery_beacon", "auth_challenge", "key_exchange", "encrypted_frame",
            "auth_result", "pair_response", "ack" -> return null
        }

        // Strict authentication + live trust check
        val authedId = session.authenticatedDeviceId
        if (authedId == null || authedId != sourceDeviceId || !security.policy.isTrusted(authedId)) {
            if (obj.has("seq")) {
                return JSONObject()
                    .put("type", "ack")
                    .put("device_id", deviceId)
                    .put("timestamp", System.currentTimeMillis())
                    .put("ack_seq", obj.optLong("seq"))
                    .put("status", "error")
                    .put("error", "unauthenticated")
                    .toString()
            }
            return null
        }

        when (type) {
            "key_action" -> {
                val key = obj.optString("key", "")
                if (key.isNotEmpty()) {
                    dispatchTvKey(key)
                    forwardToFlutter(raw)
                }
            }

            "text_input" -> {
                val text = obj.optString("text", "")
                if (text.isNotEmpty()) {
                    sendToFastInput("text ${text.replace('\n', ' ')}")
                }
            }

            "launch_app" -> {
                val pkg = obj.optString("package_name", "")
                if (isSafePackageName(pkg)) {
                    launchAppOnDevice(pkg)
                }
            }

            "clipboard_sync" -> {
                val payload = obj.optString("payload", "")
                if (payload.isNotEmpty()) {
                    EcosystemClipboardService.lastRemoteText = payload
                    mainHandler.post {
                        val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
                        cm.setPrimaryClip(ClipData.newPlainText("EcosystemSync", payload))
                    }
                }
            }

            "notification_mirror" -> {
                forwardToFlutter(raw)
                val dismissed = obj.optBoolean("dismissed", false)
                if (!dismissed) {
                    val appName = obj.optString("app_name", "Phone")
                    val title = obj.optString("title", "")
                    val body = obj.optString("body", "")
                    mainHandler.post {
                        Toast.makeText(
                            context,
                            "$appName: $title${if (body.isNotEmpty()) " — $body" else ""}",
                            Toast.LENGTH_LONG
                        ).show()
                    }
                }
            }

            "cast_intent" -> {
                forwardToFlutter(raw)
            }
        }

        if (obj.has("seq")) {
            return JSONObject()
                .put("type", "ack")
                .put("device_id", deviceId)
                .put("timestamp", System.currentTimeMillis())
                .put("ack_seq", obj.optLong("seq"))
                .put("status", "ok")
                .toString()
        }
        return null
    }

    private fun isSafePackageName(pkg: String): Boolean {
        if (pkg.isBlank() || pkg.length > 160 || !pkg.contains('.')) return false
        return pkg.all { it.isLetterOrDigit() || it == '.' || it == '_' }
    }

    private fun forwardToFlutter(rawJson: String) {
        mainHandler.post {
            MainActivity.platformChannel?.invokeMethod("onLocalPeerMessage", rawJson)
        }
    }

    private fun dispatchTvKey(key: String) {
        val code = KEY_MAP[key]
        if (code != null && sendToFastInput("key $code")) {
            return
        }

        val audio = context.getSystemService(Context.AUDIO_SERVICE) as AudioManager
        when (key) {
            "VolumeUp" -> audio.adjustStreamVolume(
                AudioManager.STREAM_MUSIC,
                AudioManager.ADJUST_RAISE,
                AudioManager.FLAG_SHOW_UI
            )
            "VolumeDown" -> audio.adjustStreamVolume(
                AudioManager.STREAM_MUSIC,
                AudioManager.ADJUST_LOWER,
                AudioManager.FLAG_SHOW_UI
            )
            "VolumeMute" -> audio.adjustStreamVolume(
                AudioManager.STREAM_MUSIC,
                AudioManager.ADJUST_TOGGLE_MUTE,
                AudioManager.FLAG_SHOW_UI
            )
            "MediaPlayPause" -> dispatchMediaKey(audio, KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE)
            "MediaPlay" -> dispatchMediaKey(audio, KeyEvent.KEYCODE_MEDIA_PLAY)
            "MediaPause" -> dispatchMediaKey(audio, KeyEvent.KEYCODE_MEDIA_PAUSE)
            "MediaStop" -> dispatchMediaKey(audio, KeyEvent.KEYCODE_MEDIA_STOP)
            "MediaNext" -> dispatchMediaKey(audio, KeyEvent.KEYCODE_MEDIA_NEXT)
            "MediaPrev" -> dispatchMediaKey(audio, KeyEvent.KEYCODE_MEDIA_PREVIOUS)
            "MediaRewind" -> dispatchMediaKey(audio, KeyEvent.KEYCODE_MEDIA_REWIND)
            "MediaFastForward" -> dispatchMediaKey(audio, KeyEvent.KEYCODE_MEDIA_FAST_FORWARD)
            "Home" -> mainHandler.post {
                val home = Intent(Intent.ACTION_MAIN).apply {
                    addCategory(Intent.CATEGORY_HOME)
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                }
                try { context.startActivity(home) } catch (_: Exception) {}
            }
            "Voice" -> mainHandler.post {
                val voice = Intent(Intent.ACTION_VOICE_COMMAND).apply {
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                }
                try { context.startActivity(voice) } catch (_: Exception) {}
            }
        }
    }

    private fun dispatchMediaKey(audio: AudioManager, keyCode: Int) {
        audio.dispatchMediaKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, keyCode))
        audio.dispatchMediaKeyEvent(KeyEvent(KeyEvent.ACTION_UP, keyCode))
    }

    private fun launchAppOnDevice(pkg: String) {
        mainHandler.post {
            val launch = context.packageManager.getLeanbackLaunchIntentForPackage(pkg)
                ?: context.packageManager.getLaunchIntentForPackage(pkg)
            if (launch != null) {
                launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                try { context.startActivity(launch) } catch (_: Exception) {}
            }
        }
    }

    private fun sendToFastInput(command: String): Boolean {
        synchronized(fastLock) {
            for (attempt in 0..1) {
                try {
                    if (fastSocket == null || fastSocket!!.isClosed || fastWriter == null) {
                        val s = Socket("127.0.0.1", FAST_INPUT_TCP_PORT)
                        s.tcpNoDelay = true
                        s.soTimeout = 1500
                        val reader = s.getInputStream().bufferedReader()
                        val writer = PrintWriter(s.getOutputStream(), true)
                        val banner = reader.readLine() ?: throw IllegalStateException("EOF")
                        if (banner.startsWith("READY_AUTH_REQUIRED")) {
                            writer.println("auth ${security.getOrCreateFastInputToken()}")
                            val authResp = reader.readLine()
                            if (authResp != "OK") {
                                throw SecurityException("FastInputDaemon auth rejected")
                            }
                        }
                        fastSocket = s
                        fastWriter = writer
                    }
                    fastWriter!!.println(command)
                    if (!fastWriter!!.checkError()) {
                        return true
                    }
                } catch (_: Exception) {
                }
                try { fastSocket?.close() } catch (_: Exception) {}
                fastSocket = null
                fastWriter = null
            }
        }
        return false
    }

    // --- Authenticated LAN HTTP File Upload / List Server on Port 8901 ---

    private fun runHttpFileServer() {
        try {
            val server = ServerSocket(HTTP_PORT)
            httpServerSocket = server
            while (running) {
                val client = server.accept()
                executor.execute { handleHttpClient(client) }
            }
        } catch (_: Exception) {
        }
    }

    private fun ecosystemDownloadDir(): File {
        val base = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
        val dir = File(base, "Ecosystem")
        if (!dir.exists()) dir.mkdirs()
        return dir
    }

    private fun createUniqueFile(dir: File, filename: String): File {
        val dot = filename.lastIndexOf('.')
        val stem = if (dot > 0) filename.substring(0, dot) else filename
        val ext = if (dot > 0) filename.substring(dot) else ""
        for (idx in 0 until 1000) {
            val candidateName = if (idx == 0) filename else "$stem ($idx)$ext"
            val candidate = File(dir, candidateName)
            if (candidate.createNewFile()) {
                return candidate
            }
        }
        throw IllegalStateException("Too many colliding filenames")
    }

    private fun handleHttpClient(socket: Socket) {
        try {
            val input = BufferedInputStream(socket.getInputStream())
            val output = BufferedOutputStream(socket.getOutputStream())
            val reqLine = readAsciiLine(input) ?: return
            val parts = reqLine.split(" ")
            if (parts.size < 2) return
            val method = parts[0]
            val targetPath = parts[1]

            val headers = HashMap<String, String>()
            while (true) {
                val line = readAsciiLine(input) ?: break
                if (line.isEmpty()) break
                val idx = line.indexOf(':')
                if (idx > 0) {
                    headers[line.substring(0, idx).trim().lowercase()] =
                        line.substring(idx + 1).trim()
                }
            }

            // Reject any browser-originated request
            if (headers.containsKey("origin")) {
                sendHttpResponse(output, 403, "text/plain", "Browser Origin not permitted")
                return
            }

            // Require valid Bearer session token issued after Ed25519 authentication
            val authHeader = headers["authorization"] ?: ""
            val bearer = if (authHeader.startsWith("Bearer ")) authHeader.substring(7).trim() else null
            if (security.policy.validateSessionToken(bearer) == null) {
                sendHttpResponse(output, 401, "text/plain", "Unauthorized")
                return
            }

            if (method == "GET" && targetPath.startsWith("/files")) {
                val dir = ecosystemDownloadDir()
                val arr = JSONArray()
                dir.listFiles()?.filter { it.isFile }?.sortedByDescending { it.lastModified() }
                    ?.take(30)?.forEach { f ->
                        arr.put(
                            JSONObject()
                                .put("name", f.name)
                                .put("size_bytes", f.length())
                                .put("modified_ms", f.lastModified())
                                .put("path", f.absolutePath)
                        )
                    }
                sendHttpResponse(output, 200, "application/json", arr.toString())
                return
            }

            if (method == "POST" && targetPath.startsWith("/upload")) {
                val contentLength = headers["content-length"]?.toLongOrNull() ?: -1L
                if (contentLength > MAX_UPLOAD_BYTES) {
                    sendHttpResponse(output, 413, "text/plain", "Payload Too Large")
                    return
                }

                val rawName = parseQueryParam(targetPath, "name") ?: "shared_file.bin"
                val safeName = sanitizeFilename(rawName)
                val dest = createUniqueFile(ecosystemDownloadDir(), safeName)

                var written = 0L
                var overflow = false
                try {
                    FileOutputStream(dest).use { fos ->
                        val buf = ByteArray(65536)
                        if (contentLength >= 0) {
                            var remaining = contentLength
                            while (remaining > 0) {
                                val toRead = minOf(buf.size.toLong(), remaining).toInt()
                                val n = input.read(buf, 0, toRead)
                                if (n <= 0) break
                                written += n
                                if (written > MAX_UPLOAD_BYTES) {
                                    overflow = true
                                    break
                                }
                                fos.write(buf, 0, n)
                                remaining -= n
                            }
                        } else {
                            while (true) {
                                val n = input.read(buf)
                                if (n <= 0) break
                                written += n
                                if (written > MAX_UPLOAD_BYTES) {
                                    overflow = true
                                    break
                                }
                                fos.write(buf, 0, n)
                            }
                        }
                    }
                } catch (e: Exception) {
                    dest.delete()
                    sendHttpResponse(output, 500, "text/plain", "Upload failed")
                    return
                }

                if (overflow) {
                    dest.delete()
                    sendHttpResponse(output, 413, "text/plain", "Payload Too Large")
                    return
                }

                MediaScannerConnection.scanFile(context, arrayOf(dest.absolutePath), null, null)
                mainHandler.post {
                    Toast.makeText(context, "Received file: ${dest.name}", Toast.LENGTH_LONG).show()
                }

                val resp = JSONObject()
                    .put("status", "ok")
                    .put("filename", dest.name)
                    .put("size_bytes", written)
                    .put("saved_path", dest.absolutePath)
                    .toString()
                sendHttpResponse(output, 200, "application/json", resp)
                return
            }

            sendHttpResponse(output, 404, "text/plain", "Not Found")
        } catch (_: Exception) {
        } finally {
            try { socket.close() } catch (_: Exception) {}
        }
    }

    private fun parseQueryParam(path: String, key: String): String? {
        val qIdx = path.indexOf('?')
        if (qIdx < 0) return null
        val query = path.substring(qIdx + 1)
        for (pair in query.split('&')) {
            val eq = pair.indexOf('=')
            if (eq > 0 && pair.substring(0, eq) == key) {
                return try {
                    URLDecoder.decode(pair.substring(eq + 1), "UTF-8")
                } catch (_: Exception) {
                    pair.substring(eq + 1)
                }
            }
        }
        return null
    }

    private fun sanitizeFilename(name: String): String {
        val base = File(name).name
        val cleaned = base.map { c ->
            if (c.isLetterOrDigit() || c in listOf('.', '-', '_', ' ')) c else '_'
        }.joinToString("")
        return if (cleaned.isBlank() || cleaned == "." || cleaned == "..") "file.bin" else cleaned
    }

    private fun sendHttpResponse(output: OutputStream, status: Int, mime: String, body: String) {
        val bytes = body.toByteArray(Charsets.UTF_8)
        val statusText = when (status) {
            200 -> "OK"
            400 -> "Bad Request"
            401 -> "Unauthorized"
            403 -> "Forbidden"
            413 -> "Payload Too Large"
            500 -> "Internal Server Error"
            else -> "Not Found"
        }
        val head = "HTTP/1.1 $status $statusText\r\n" +
            "Content-Type: $mime; charset=utf-8\r\n" +
            "Content-Length: ${bytes.size}\r\n" +
            "Connection: close\r\n\r\n"
        output.write(head.toByteArray(Charsets.US_ASCII))
        output.write(bytes)
        output.flush()
    }

    // --- Minimal RFC 6455 Helpers ---

    private fun readHttpHeaders(input: InputStream): Map<String, String>? {
        readAsciiLine(input) ?: return null
        val map = HashMap<String, String>()
        while (true) {
            val line = readAsciiLine(input) ?: return null
            if (line.isEmpty()) break
            val idx = line.indexOf(':')
            if (idx > 0) {
                map[line.substring(0, idx).trim().lowercase()] = line.substring(idx + 1).trim()
            }
        }
        return map
    }

    private fun readAsciiLine(input: InputStream): String? {
        val sb = StringBuilder()
        while (true) {
            val b = input.read()
            if (b == -1) return if (sb.isEmpty()) null else sb.toString()
            if (b == '\n'.code) break
            if (b != '\r'.code) sb.append(b.toChar())
        }
        return sb.toString()
    }

    private fun computeWsAccept(key: String): String {
        val md = MessageDigest.getInstance("SHA-1")
        val digest = md.digest((key.trim() + WS_MAGIC).toByteArray(Charsets.US_ASCII))
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            Base64.getEncoder().encodeToString(digest)
        } else {
            android.util.Base64.encodeToString(digest, android.util.Base64.NO_WRAP)
        }
    }

    private fun readExact(input: InputStream, n: Int): ByteArray? {
        val buf = ByteArray(n)
        var off = 0
        while (off < n) {
            val r = input.read(buf, off, n - off)
            if (r <= 0) return null
            off += r
        }
        return buf
    }

    private fun readWsFrame(input: InputStream): Pair<Int, ByteArray>? {
        val head = readExact(input, 2) ?: return null
        val opcode = head[0].toInt() and 0x0F
        val masked = (head[1].toInt() and 0x80) != 0
        var length = (head[1].toInt() and 0x7F).toLong()
        if (length == 126L) {
            val ext = readExact(input, 2) ?: return null
            length = (((ext[0].toInt() and 0xFF) shl 8) or (ext[1].toInt() and 0xFF)).toLong()
        } else if (length == 127L) {
            val ext = readExact(input, 8) ?: return null
            length = 0L
            for (i in 0 until 8) {
                length = (length shl 8) or (ext[i].toLong() and 0xFFL)
            }
        }
        if (length < 0 || length > 16L * 1024L * 1024L) return null
        val mask = if (masked) (readExact(input, 4) ?: return null) else ByteArray(0)
        val payload = if (length > 0) (readExact(input, length.toInt()) ?: return null) else ByteArray(0)
        if (masked) {
            for (i in payload.indices) {
                payload[i] = (payload[i].toInt() xor mask[i and 3].toInt()).toByte()
            }
        }
        return Pair(opcode, payload)
    }

    private fun writeWsText(output: OutputStream, text: String) {
        writeWsFrame(output, 0x1, text.toByteArray(Charsets.UTF_8))
    }

    private fun writeWsFrame(output: OutputStream, opcode: Int, payload: ByteArray) {
        val len = payload.size
        output.write(0x80 or (opcode and 0x0F))
        when {
            len < 126 -> output.write(len)
            len < 65536 -> {
                output.write(126)
                output.write((len shr 8) and 0xFF)
                output.write(len and 0xFF)
            }
            else -> {
                output.write(127)
                val l = len.toLong()
                for (shift in 56 downTo 0 step 8) {
                    output.write(((l shr shift) and 0xFFL).toInt())
                }
            }
        }
        output.write(payload)
        output.flush()
    }

    private fun getLocalIpv4(): String {
        try {
            val ifaces = NetworkInterface.getNetworkInterfaces()
            while (ifaces.hasMoreElements()) {
                val iface = ifaces.nextElement()
                if (iface.isLoopback || !iface.isUp) continue
                val addrs = iface.inetAddresses
                while (addrs.hasMoreElements()) {
                    val addr = addrs.nextElement()
                    if (addr is Inet4Address && !addr.isLoopbackAddress) {
                        return addr.hostAddress ?: "127.0.0.1"
                    }
                }
            }
        } catch (_: Exception) {
        }
        return "127.0.0.1"
    }
}
