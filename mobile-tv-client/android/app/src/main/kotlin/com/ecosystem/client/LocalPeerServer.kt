package com.ecosystem.client

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.database.ContentObserver
import android.media.AudioManager
import android.media.MediaScannerConnection
import android.net.Uri
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.os.Build
import android.os.Environment
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.util.Log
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
        private const val TAG = "LocalPeerServer"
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
            "Delete" to 67,
            "ForwardDelete" to 112,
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
        var ephemeral: EphemeralKeypairKt?,
        val serverCaps: List<String>,
        val serverHelloHash: ByteArray
    ) {
        var channel: SecureChannelKt? = null
        var negotiatedCaps: List<String> = listOf("cast", "clipboard", "input")
        var authenticatedDeviceId: String? = null
        var sessionToken: String? = null
        var activeBulkTransferId: String? = null
        var activeBulkFile: java.io.RandomAccessFile? = null
        var activeBulkDeclaredSize: Long = 0L
        var activeBulkWritten: Long = 0L
        var activeBulkExpectedCounter: Long = 0L
    }

    private data class PendingTransfer(
        val transferId: String,
        val peerDeviceId: String,
        val safeName: String,
        val size: Long,
        val partFile: File,
        val metaFile: File
    )

    private val transfers = java.util.concurrent.ConcurrentHashMap<String, PendingTransfer>()
    private val defaultTvCaps = listOf(
        "cast",
        "clipboard",
        "files.v2",
        "input",
        "media_control",
        "notifications",
        "trust_circle",
        "tv_voice_search"
    )

    private class ActiveClient(
        val socket: Socket,
        val output: OutputStream,
        val session: ConnectionSession,
        val writeLock: Any = Any()
    )

    private val executor = Executors.newCachedThreadPool()
    @Volatile
    private var mouseExecutor = Executors.newSingleThreadExecutor { r ->
        Thread(r, "LocalPeerMouse").apply { isDaemon = true }
    }
    @Volatile
    private var inputExecutor = Executors.newSingleThreadExecutor { r ->
        Thread(r, "LocalPeerInput").apply { isDaemon = true }
    }
    private val mainHandler = Handler(Looper.getMainLooper())
    private val activeClients = CopyOnWriteArrayList<ActiveClient>()
    private var volumeObserver: ContentObserver? = null
    private val volumeStateLock = Any()
    private var lastObservedVolumeIndex: Int = -1
    private var lastObservedMuted: Boolean = false

    @Volatile
    private var running = false
    private var wsServerSocket: ServerSocket? = null

    private var nsdManager: NsdManager? = null
    private var registrationListener: NsdManager.RegistrationListener? = null
    private val mdnsLock = Any()

    // Dedicated TCP connection for fire-and-forget commands (key, longpress, mouse_move, etc.)
    private val fastWriteLock = Any()
    private var fastWriteSocket: Socket? = null
    private var fastWriteReader: java.io.BufferedReader? = null
    private var fastWriteWriter: PrintWriter? = null

    // Dedicated TCP connection for request/reply commands (query_media, query_focus, launch, view, search, mouse_hide, etc.)
    private val fastReqLock = Any()
    private var fastReqSocket: Socket? = null
    private var fastReqReader: java.io.BufferedReader? = null
    private var fastReqWriter: PrintWriter? = null

    @Volatile
    private var latestTvMediaJson: String? = null
    @Volatile
    private var lastTvMediaSnapshot: TvMediaSnapshot? = null
    private var tvMediaPollerThread: Thread? = null

    fun start() {
        if (running) return
        running = true
        if (mouseExecutor.isShutdown) {
            mouseExecutor = Executors.newSingleThreadExecutor { r ->
                Thread(r, "LocalPeerMouse").apply { isDaemon = true }
            }
        }
        if (inputExecutor.isShutdown) {
            inputExecutor = Executors.newSingleThreadExecutor { r ->
                Thread(r, "LocalPeerInput").apply { isDaemon = true }
            }
        }
        persistFastInputTokenFile()
        executor.execute { runWsServer() }
        registerMdns()
        registerVolumeObserver()
        startTvMediaPoller()
    }

    fun stop() {
        running = false
        unregisterVolumeObserver()
        unregisterMdns()
        tvMediaPollerThread?.interrupt()
        tvMediaPollerThread = null
        mouseExecutor.shutdownNow()
        inputExecutor.shutdownNow()
        try { wsServerSocket?.close() } catch (_: Exception) {}
        synchronized(fastWriteLock) {
            closeFastWriteLocked()
        }
        synchronized(fastReqLock) {
            closeFastReqLocked()
        }
        for (c in activeClients) {
            try { c.socket.close() } catch (_: Exception) {}
        }
        activeClients.clear()
    }

    private fun registerVolumeObserver() {
        try {
            val audio = context.getSystemService(Context.AUDIO_SERVICE) as AudioManager
            synchronized(volumeStateLock) {
                lastObservedVolumeIndex = audio.getStreamVolume(AudioManager.STREAM_MUSIC)
                lastObservedMuted = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                    audio.isStreamMute(AudioManager.STREAM_MUSIC)
                } else {
                    lastObservedVolumeIndex == 0
                }
            }
            val observer = object : ContentObserver(mainHandler) {
                override fun onChange(selfChange: Boolean, uri: Uri?) {
                    super.onChange(selfChange, uri)
                    if (running) {
                        executor.execute { pushTvVolumeIfChanged() }
                    }
                }
            }
            volumeObserver = observer
            context.contentResolver.registerContentObserver(
                Settings.System.CONTENT_URI,
                true,
                observer
            )
        } catch (_: Exception) {
        }
    }

    private fun unregisterVolumeObserver() {
        try {
            volumeObserver?.let { context.contentResolver.unregisterContentObserver(it) }
        } catch (_: Exception) {
        }
        volumeObserver = null
    }

    private fun pushTvVolumeIfChanged() {
        try {
            val audio = context.getSystemService(Context.AUDIO_SERVICE) as AudioManager
            val cur = audio.getStreamVolume(AudioManager.STREAM_MUSIC)
            val max = audio.getStreamMaxVolume(AudioManager.STREAM_MUSIC).coerceAtLeast(1)
            val muted = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                audio.isStreamMute(AudioManager.STREAM_MUSIC)
            } else {
                cur == 0
            }
            synchronized(volumeStateLock) {
                if (cur == lastObservedVolumeIndex && muted == lastObservedMuted) {
                    return
                }
                lastObservedVolumeIndex = cur
                lastObservedMuted = muted
            }
            val snap = lastTvMediaSnapshot
            val volScalar = (cur.toFloat() / max.toFloat()).coerceIn(0f, 1f)
            val payload = if (snap != null && (snap.status == "playing" || snap.title.isNotEmpty())) {
                val updated = snap.copy(
                    volume = volScalar,
                    volumeIndex = cur,
                    volumeMax = max,
                    muted = muted
                )
                lastTvMediaSnapshot = updated
                TvMediaDumpsysParser.toMediaStateJson(
                    deviceId = deviceId,
                    timestampMs = System.currentTimeMillis(),
                    snap = updated
                )
            } else {
                QuickActionHelpers.buildTvVolumeMediaStatePayload(
                    deviceId = deviceId,
                    timestampMs = System.currentTimeMillis(),
                    volume = volScalar,
                    muted = muted
                )
            }
            latestTvMediaJson = payload
            broadcastMediaPayload(payload)
        } catch (_: Exception) {
        }
    }

    private fun isMediaCapableClient(client: ActiveClient): Boolean {
        val caps = client.session.negotiatedCaps
        return client.session.authenticatedDeviceId != null &&
            client.session.activeBulkFile == null &&
            "media_control" in caps &&
            caps.any { it != "files.v2" }
    }

    private fun broadcastMediaPayload(payload: String) {
        for (client in activeClients) {
            if (isMediaCapableClient(client)) {
                sendEncryptedPush(client, payload)
            }
        }
        EcosystemClipboardService.sendRawJson(payload)
    }

    private fun startTvMediaPoller() {
        tvMediaPollerThread?.interrupt()
        val t = Thread {
            var lastHash = ""
            while (running && !Thread.currentThread().isInterrupted) {
                try {
                    val hasObserver = activeClients.any { isMediaCapableClient(it) } ||
                        EcosystemClipboardService.hasAuthenticatedPeer("pc")
                    if (hasObserver) {
                        val directMedia = EcosystemNotificationListener.queryActiveMediaSnapshotJson(
                            context = context,
                            targetRole = "tv"
                        )
                        if (directMedia != null) {
                            val (json, signature) = directMedia
                            val posMs = if (json.has("position_ms")) json.optLong("position_ms", -1L).takeIf { it >= 0L } else null
                            val durMs = if (json.has("duration_ms")) json.optLong("duration_ms", -1L).takeIf { it > 0L } else null
                            lastTvMediaSnapshot = TvMediaSnapshot(
                                player = json.optString("player", "Android TV"),
                                packageName = json.optString("package_name", "").ifBlank { null },
                                status = json.optString("status", "stopped"),
                                title = json.optString("title", ""),
                                artist = json.optString("artist", "").ifBlank { null },
                                album = json.optString("album", "").ifBlank { null },
                                volume = if (json.has("volume")) json.optDouble("volume", 0.0).toFloat() else null,
                                volumeIndex = null,
                                volumeMax = 100,
                                muted = json.optBoolean("muted", false),
                                positionMs = posMs,
                                durationMs = durMs,
                                canSeek = json.optBoolean("can_seek", false),
                                canNext = json.optBoolean("can_next", true),
                                canPrev = json.optBoolean("can_prev", true)
                            )
                            val posBucket = (posMs ?: 0L) / 3000L
                            val sigWithPos = "$signature|$durMs|$posBucket"
                            if (sigWithPos != lastHash) {
                                lastHash = sigWithPos
                                val payload = json.toString()
                                latestTvMediaJson = payload
                                broadcastMediaPayload(payload)
                            }
                        } else {
                            val reply = sendFastInputRequest("query_media", 3500)
                            if (reply != null && reply.startsWith("MEDIA ")) {
                                val b64 = reply.substring(6).trim()
                                val decoded = try {
                                    String(
                                        android.util.Base64.decode(b64, android.util.Base64.DEFAULT),
                                        Charsets.UTF_8
                                    )
                                } catch (_: Exception) {
                                    ""
                                }
                                if (decoded.isNotEmpty()) {
                                    val snap = TvMediaDumpsysParser.parse(
                                        decoded,
                                        nowElapsedMs = android.os.SystemClock.elapsedRealtime()
                                    )
                                    if (snap != null) {
                                        lastTvMediaSnapshot = snap
                                        val posBucket = (snap.positionMs ?: 0L) / 3000L
                                        val signature = "${snap.packageName}|${snap.status}|${snap.title}|${snap.artist}|${snap.volumeIndex}|${snap.volumeMax}|${snap.muted}|${snap.canNext}|${snap.canPrev}|${snap.durationMs}|$posBucket"
                                        if (signature != lastHash) {
                                            lastHash = signature
                                            val payload = TvMediaDumpsysParser.toMediaStateJson(
                                                deviceId = deviceId,
                                                timestampMs = System.currentTimeMillis(),
                                                snap = snap
                                            )
                                            latestTvMediaJson = payload
                                            broadcastMediaPayload(payload)
                                        }
                                    }
                                }
                            }
                        }
                    }
                    Thread.sleep(3000L)
                } catch (_: InterruptedException) {
                    break
                } catch (_: Exception) {
                    try {
                        Thread.sleep(3000L)
                    } catch (_: InterruptedException) {
                        break
                    }
                }
            }
        }
        t.isDaemon = true
        t.name = "EcosystemTvMediaPoller"
        tvMediaPollerThread = t
        t.start()
    }

    private fun sendEncryptedPush(client: ActiveClient, plaintextJson: String) {
        synchronized(client.writeLock) {
            val ch = client.session.channel ?: return
            if (client.session.authenticatedDeviceId == null || client.socket.isClosed) return
            try {
                val (encCounter, encCt) = ch.encryptText(plaintextJson)
                val wrapped = JSONObject()
                    .put("type", "encrypted_frame")
                    .put("device_id", deviceId)
                    .put("timestamp", System.currentTimeMillis())
                    .put("counter", encCounter)
                    .put("ciphertext", encCt)
                    .toString()
                writeWsText(client.output, wrapped)
            } catch (_: Exception) {
            }
        }
    }

    internal fun hasClipboardClients(): Boolean {
        return activeClients.any { client ->
            client.session.authenticatedDeviceId != null &&
                client.session.activeBulkFile == null &&
                "clipboard" in client.session.negotiatedCaps &&
                client.session.negotiatedCaps.any { it != "files.v2" }
        }
    }

    internal fun broadcastClipboard(rawJson: String, excludeDeviceId: String? = null): Boolean {
        var sentAny = false
        for (client in activeClients) {
            val cid = client.session.authenticatedDeviceId
            val caps = client.session.negotiatedCaps
            if (cid != null &&
                cid != excludeDeviceId &&
                client.session.activeBulkFile == null &&
                "clipboard" in caps &&
                caps.any { it != "files.v2" }
            ) {
                sendEncryptedPush(client, rawJson)
                sentAny = true
            }
        }
        return sentAny
    }

    private fun persistFastInputTokenFile() {
        FastInputClient.ensureTokenFiles(context, security)
    }

    fun reregisterMdns() {
        synchronized(mdnsLock) {
            if (!running) return
            unregisterMdns()
            registerMdns()
        }
    }

    private fun registerMdns() {
        synchronized(mdnsLock) {
            try {
                if (registrationListener != null) return
                val mgr = context.getSystemService(Context.NSD_SERVICE) as NsdManager
                nsdManager = mgr
                val serviceInfo = NsdServiceInfo().apply {
                    serviceName = Build.MODEL.ifBlank { "Ecosystem-TV" }
                    serviceType = "_ecosystem._tcp."
                    port = WS_PORT
                    setAttribute("device_id", deviceId)
                    setAttribute("device_type", deviceType)
                    setAttribute("fingerprint", security.fingerprint())
                    setAttribute("proto", "1.1")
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
    }

    private fun unregisterMdns() {
        synchronized(mdnsLock) {
            try {
                registrationListener?.let { nsdManager?.unregisterService(it) }
            } catch (_: Exception) {
            }
            registrationListener = null
        }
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
        val srvHelloHash = CryptoPrimitives.helloCapsHash(1, 1, defaultTvCaps)
        val session = ConnectionSession(CryptoPrimitives.generateNonce(), eph, defaultTvCaps, srvHelloHash)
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

            val activeClient = ActiveClient(socket, output, session)
            var pushedInitialMedia = false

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
                .put("app_version", "1.8.1")
                .toString()

            // 2) Mutual-auth challenge binding serverHelloHash (proto 1.1 + caps)
            val srvSig = security.signServerHandshake(
                deviceId, session.serverNonce, eph.publicBytes, srvHelloHash
            )
            val challengeJson = JSONObject()
                .put("type", "auth_challenge")
                .put("device_id", deviceId)
                .put("timestamp", System.currentTimeMillis())
                .put("nonce", CryptoPrimitives.encodeBase64(session.serverNonce))
                .put("ephemeral_pubkey", eph.publicBase64())
                .put("server_pubkey", security.publicKeyBase64())
                .put("server_signature", srvSig)
                .put("proto", JSONObject().put("major", 1).put("minor", 1))
                .put("caps", JSONArray(defaultTvCaps))
                .put("app_version", "1.8.1")
            security.myCertificateJson(deviceId)?.let { challengeJson.put("device_cert", it) }
            val challenge = challengeJson.toString()
            synchronized(activeClient.writeLock) {
                writeWsText(output, beacon)
                writeWsText(output, challenge)
            }
            activeClients.add(activeClient)

            while (running && !socket.isClosed) {
                val frame = readWsFrame(input) ?: break
                when (frame.first) {
                    0x2 -> {
                        // Bulk encrypted upload binary frame: [u32 counter (BE)][AEAD ciphertext]
                        val activeCh = session.channel ?: break
                        val raf = session.activeBulkFile ?: break
                        val bin = frame.second
                        if (bin.size < 20) break
                        val counter = java.nio.ByteBuffer.wrap(bin, 0, 4)
                            .order(java.nio.ByteOrder.BIG_ENDIAN).int.toLong() and 0xFFFFFFFFL
                        if (counter != session.activeBulkExpectedCounter) break
                        val pt = try {
                            activeCh.openBytes(counter, bin.copyOfRange(4, bin.size))
                        } catch (_: Exception) {
                            break
                        }
                        if (session.activeBulkWritten + pt.size > session.activeBulkDeclaredSize) break
                        raf.write(pt)
                        session.activeBulkWritten += pt.size
                        session.activeBulkExpectedCounter += 1L
                    }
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

                                val protoObj = outer.optJSONObject("proto")
                                val srvHashForBind: ByteArray?
                                val cliHashForBind: ByteArray?
                                if (protoObj == null) {
                                    session.negotiatedCaps = CryptoPrimitives.intersectCaps(
                                        session.serverCaps, listOf("cast", "clipboard", "input")
                                    )
                                    srvHashForBind = null
                                    cliHashForBind = null
                                } else {
                                    val major = protoObj.optInt("major", 0)
                                    val minor = protoObj.optInt("minor", 0)
                                    if (major != 1) {
                                        val verErr = JSONObject()
                                            .put("type", "error")
                                            .put("device_id", deviceId)
                                            .put("timestamp", System.currentTimeMillis())
                                            .put("code", "E_PROTOCOL_VERSION")
                                            .put("message", "Unsupported protocol major version $major.$minor (supported: 1.0..1.1)")
                                            .put("supported_range", "1.0..1.1")
                                            .put("retryable", false)
                                            .toString()
                                        synchronized(activeClient.writeLock) {
                                            writeWsText(output, verErr)
                                        }
                                        break
                                    }
                                    val capsArr = outer.optJSONArray("caps")
                                    val cliCaps = if (capsArr != null) {
                                        (0 until capsArr.length()).map { capsArr.getString(it) }
                                    } else {
                                        listOf("cast", "clipboard", "input")
                                    }
                                    session.negotiatedCaps = CryptoPrimitives.intersectCaps(session.serverCaps, cliCaps)
                                    srvHashForBind = session.serverHelloHash
                                    cliHashForBind = CryptoPrimitives.helloCapsHash(major, minor, cliCaps)
                                }

                                session.channel = myEph.deriveChannel(
                                    isServer = true,
                                    serverDeviceId = deviceId,
                                    serverEd25519Pub = security.publicKeyBytes(),
                                    serverNonce = session.serverNonce,
                                    clientNonce = cliNonce,
                                    peerEphemeralPub = peerEph,
                                    serverHelloHash = srvHashForBind,
                                    clientHelloHash = cliHashForBind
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
                                synchronized(activeClient.writeLock) {
                                    writeWsText(output, errAck)
                                }
                            }
                            continue
                        }

                        // Phase B: Encrypted AEAD channel active — reject any unencrypted frame
                        if (outer.optString("type") != "encrypted_frame") {
                            Log.w(TAG, "Closing peer ${session.authenticatedDeviceId ?: "?"}: unencrypted frame ${outer.optString("type")}")
                            break
                        }
                        val counter = outer.optLong("counter", -1L)
                        val ciphertext = outer.optString("ciphertext", "")
                        val decrypted = try {
                            activeCh.decryptText(counter, ciphertext)
                        } catch (e: Exception) {
                            Log.w(TAG, "Decrypt failed from peer ${session.authenticatedDeviceId ?: "?"}: ${e.message}")
                            break
                        }

                        val reply = handleIncomingMessage(decrypted, session, activeCh.channelBinding, counter)
                        if (reply != null) {
                            synchronized(activeClient.writeLock) {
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
                        if (!pushedInitialMedia && isMediaCapableClient(activeClient)) {
                            pushedInitialMedia = true
                            latestTvMediaJson?.let { sendEncryptedPush(activeClient, it) }
                        }
                    }
                    0x8 -> break // Close
                    0x9 -> synchronized(activeClient.writeLock) {
                        writeWsFrame(output, 0xA, frame.second) // Ping -> Pong
                    }
                }
            }
        } catch (e: Exception) {
            if (running) {
                Log.w(TAG, "WS client loop ended: ${e.javaClass.simpleName}: ${e.message}")
            }
        } finally {
            try { session.activeBulkFile?.close() } catch (_: Exception) {}
            security.policy.revokeSessionToken(session.sessionToken)
            activeClients.removeIf { it.socket === socket }
            try { socket.close() } catch (_: Exception) {}
        }
    }

    private fun handleIncomingMessage(
        raw: String,
        session: ConnectionSession,
        channelBinding: ByteArray,
        frameCounter: Long
    ): String? {
        val obj = try {
            JSONObject(raw)
        } catch (_: Exception) {
            return JSONObject()
                .put("type", "error")
                .put("device_id", deviceId)
                .put("timestamp", System.currentTimeMillis())
                .put("code", "E_BAD_REQUEST")
                .put("message", "Malformed JSON")
                .toString()
        }

        val type = obj.optString("type")
        val sourceDeviceId = obj.optString("device_id", "")
        val msgId = obj.optString("id", "").ifBlank { null }

        fun errorReply(code: String, message: String, retryable: Boolean = false): String {
            val o = JSONObject()
                .put("type", "error")
                .put("device_id", deviceId)
                .put("timestamp", System.currentTimeMillis())
                .put("code", code)
                .put("message", message)
                .put("retryable", retryable)
            if (msgId != null) o.put("ref", msgId)
            return o.toString()
        }

        when (type) {
            "auth_response" -> {
                val sig = obj.optString("signature", "")
                if (sourceDeviceId.isNotBlank() && security.trustCircle.isRevoked(sourceDeviceId)) {
                    security.revokePeer(sourceDeviceId)
                    return JSONObject()
                        .put("type", "auth_result")
                        .put("device_id", deviceId)
                        .put("timestamp", System.currentTimeMillis())
                        .put("authenticated", false)
                        .put("reason", "Device revoked by Trust Circle CRL")
                        .toString()
                }
                val ok = sourceDeviceId.isNotBlank() && (
                    security.policy.verifyTrustedPeer(sourceDeviceId, channelBinding, sig) ||
                        security.verifyAndAdmitCirclePeer(
                            sourceDeviceId,
                            channelBinding,
                            sig,
                            obj.optJSONObject("device_cert")
                        )
                    )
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
                        .put("negotiated_caps", JSONArray(session.negotiatedCaps))
                        .toString()
                } else {
                    Log.w(TAG, "Auth rejected for device_id=$sourceDeviceId")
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
                        .put("negotiated_caps", JSONArray(session.negotiatedCaps))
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
            "auth_result", "pair_response", "error", "ack" -> return null
        }

        // Strict authentication + live trust & CRL check
        val authedId = session.authenticatedDeviceId
        if (authedId == null ||
            authedId != sourceDeviceId ||
            !security.policy.isTrusted(authedId) ||
            security.trustCircle.isRevoked(authedId)
        ) {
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
            return errorReply("E_FORBIDDEN", "unauthenticated")
        }

        when (type) {
            "transfer_offer" -> {
                val tid = obj.optString("transfer_id", "")
                val name = sanitizeFilename(obj.optString("name", "file.bin"))
                val size = obj.optLong("size", -1L)
                if (tid.isBlank() || size < 0 || size > 4L * 1024L * 1024L * 1024L) {
                    return errorReply("E_TOO_LARGE", "Invalid or oversized file offer")
                }
                val dir = ecosystemDownloadDir()
                val safeTid = sanitizeFilename(tid)
                val partFile = File(dir, "$name.$safeTid.part")
                val metaFile = File(dir, "$name.$safeTid.part.meta.json")
                val offset = if (partFile.exists() && partFile.length() <= size) partFile.length() else 0L
                transfers[tid] = PendingTransfer(tid, authedId, name, size, partFile, metaFile)
                mainHandler.post {
                    Toast.makeText(context, "Receiving $name...", Toast.LENGTH_SHORT).show()
                }
                return JSONObject()
                    .put("type", "transfer_accept")
                    .put("device_id", deviceId)
                    .put("timestamp", System.currentTimeMillis())
                    .put("transfer_id", tid)
                    .put("offset", offset)
                    .toString()
            }

            "transfer_open" -> {
                val tid = obj.optString("transfer_id", "")
                val offset = obj.optLong("offset", 0L)
                val pending = transfers[tid]
                if (pending == null || pending.peerDeviceId != authedId || offset < 0 || offset > pending.size) {
                    return errorReply("E_FORBIDDEN", "Invalid transfer_open")
                }
                val raf = java.io.RandomAccessFile(pending.partFile, "rw")
                raf.setLength(offset)
                raf.seek(offset)
                session.activeBulkTransferId = tid
                session.activeBulkFile = raf
                session.activeBulkDeclaredSize = pending.size
                session.activeBulkWritten = offset
                session.activeBulkExpectedCounter = frameCounter + 1L
                return JSONObject()
                    .put("type", "transfer_accept")
                    .put("device_id", deviceId)
                    .put("timestamp", System.currentTimeMillis())
                    .put("transfer_id", tid)
                    .put("offset", offset)
                    .toString()
            }

            "transfer_done" -> {
                val tid = obj.optString("transfer_id", "")
                val expectedSha = obj.optString("sha256", "")
                val pending = transfers[tid] ?: return errorReply("E_BAD_REQUEST", "Unknown transfer_id")
                try { session.activeBulkFile?.close() } catch (_: Exception) {}
                session.activeBulkFile = null
                val md = MessageDigest.getInstance("SHA-256")
                pending.partFile.inputStream().use { ins ->
                    val buf = ByteArray(65536)
                    while (true) {
                        val n = ins.read(buf)
                        if (n <= 0) break
                        md.update(buf, 0, n)
                    }
                }
                val actualSha = md.digest().joinToString("") { "%02x".format(it) }
                if (!actualSha.equals(expectedSha, ignoreCase = true)) {
                    return errorReply("E_BAD_REQUEST", "SHA-256 verification failed", retryable = true)
                }
                val dest = createUniqueFile(ecosystemDownloadDir(), pending.safeName)
                if (!pending.partFile.renameTo(dest)) {
                    pending.partFile.copyTo(dest, overwrite = true)
                    pending.partFile.delete()
                }
                pending.metaFile.delete()
                transfers.remove(tid)
                MediaScannerConnection.scanFile(context, arrayOf(dest.absolutePath), null, null)
                mainHandler.post {
                    Toast.makeText(context, "Saved ${dest.name}", Toast.LENGTH_SHORT).show()
                }
                return JSONObject()
                    .put("type", "transfer_done")
                    .put("device_id", deviceId)
                    .put("timestamp", System.currentTimeMillis())
                    .put("transfer_id", tid)
                    .put("total_bytes", dest.length())
                    .put("sha256", actualSha)
                    .toString()
            }

            "transfer_cancel" -> {
                val tid = obj.optString("transfer_id", "")
                transfers.remove(tid)?.let {
                    it.partFile.delete()
                    it.metaFile.delete()
                }
                return null
            }

            "key_action" -> {
                val key = obj.optString("key", "")
                val longPress = obj.optBoolean("long_press", false)
                if (key.isNotEmpty()) {
                    inputExecutor.execute { dispatchTvKey(key, longPress) }
                    forwardToFlutter(raw)
                }
            }

            "mouse_move" -> {
                val dx = obj.optDouble("dx", 0.0)
                val dy = obj.optDouble("dy", 0.0)
                val cmd = FastInputClient.formatMouseMoveCommand(dx, dy)
                if (cmd != null) {
                    mouseExecutor.execute { sendToFastInput(cmd) }
                }
            }

            "mouse_click" -> {
                val button = obj.optString("button", "left")
                val btnState = obj.optString("state", "click")
                val cmd = FastInputClient.formatMouseClickCommand(button, btnState)
                if (cmd != null) {
                    mouseExecutor.execute { sendToFastInput(cmd) }
                }
            }

            "mouse_scroll" -> {
                val dx = obj.optDouble("dx", 0.0)
                val dy = obj.optDouble("dy", 0.0)
                val cmd = FastInputClient.formatMouseScrollCommand(dx, dy)
                if (cmd != null) {
                    mouseExecutor.execute { sendToFastInput(cmd) }
                }
            }

            "remote_pointer" -> {
                if (obj.optString("action", "") == "mouse_hide") {
                    mouseExecutor.execute { sendFastInputRequest("mouse_hide", 1500) }
                } else {
                    forwardToFlutter(raw)
                }
            }

            "media_control" -> {
                val action = obj.optString("action", "")
                val vol = if (obj.has("volume") && !obj.isNull("volume")) obj.optDouble("volume", Double.NaN) else Double.NaN
                val posMs = if (obj.has("position_ms") && !obj.isNull("position_ms")) {
                    obj.optLong("position_ms", -1L).takeIf { it >= 0L }
                } else {
                    null
                }
                inputExecutor.execute {
                    if (action == "seek" && posMs != null) {
                        if (EcosystemNotificationListener.dispatchMediaTransportAction(context, "seek", posMs)) {
                            return@execute
                        }
                        val prevPos = lastTvMediaSnapshot?.positionMs ?: 0L
                        if (posMs >= prevPos) {
                            dispatchTvKey("MediaFastForward", false)
                        } else {
                            dispatchTvKey("MediaRewind", false)
                        }
                        return@execute
                    }
                    val audio = context.getSystemService(Context.AUDIO_SERVICE) as AudioManager
                    when (action) {
                        "play_pause" -> dispatchTvKey("MediaPlayPause", false)
                        "play" -> dispatchTvKey("MediaPlay", false)
                        "pause" -> dispatchTvKey("MediaPause", false)
                        "next" -> dispatchTvKey("MediaNext", false)
                        "previous" -> dispatchTvKey("MediaPrev", false)
                        "stop" -> dispatchTvKey("MediaStop", false)
                        "rewind" -> dispatchTvKey("MediaRewind", false)
                        "fast_forward" -> dispatchTvKey("MediaFastForward", false)
                        "volume_up" -> audio.adjustStreamVolume(
                            AudioManager.STREAM_MUSIC,
                            AudioManager.ADJUST_RAISE,
                            AudioManager.FLAG_SHOW_UI
                        )
                        "volume_down" -> audio.adjustStreamVolume(
                            AudioManager.STREAM_MUSIC,
                            AudioManager.ADJUST_LOWER,
                            AudioManager.FLAG_SHOW_UI
                        )
                        "volume_mute" -> audio.adjustStreamVolume(
                            AudioManager.STREAM_MUSIC,
                            AudioManager.ADJUST_TOGGLE_MUTE,
                            AudioManager.FLAG_SHOW_UI
                        )
                        "set_volume" -> if (!vol.isNaN()) {
                            val maxVol = audio.getStreamMaxVolume(AudioManager.STREAM_MUSIC).coerceAtLeast(1)
                            val idx = (vol.coerceIn(0.0, 1.0) * maxVol).toInt().coerceIn(0, maxVol)
                            audio.setStreamVolume(AudioManager.STREAM_MUSIC, idx, AudioManager.FLAG_SHOW_UI)
                        }
                    }
                }
            }

            "text_input" -> {
                val text = obj.optString("text", "")
                if (text.isNotEmpty()) {
                    executor.execute { injectRemoteText(text) }
                }
            }

            "launch_app" -> {
                val pkg = obj.optString("package_name", "")
                if (isSafePackageName(pkg)) {
                    launchAppOnDevice(pkg)
                }
            }

            "clipboard_sync" -> {
                val mime = obj.optString("mime_type", "text/plain")
                val payload = obj.optString("payload", "")
                val declaredHash = obj.optString("content_hash", "")
                if (payload.isNotEmpty()) {
                    val computedHash = if (declaredHash.isNotEmpty()) {
                        declaredHash
                    } else {
                        EcosystemClipboardService.sha256Hex(payload.toByteArray(Charsets.UTF_8))
                    }
                    if (computedHash != EcosystemClipboardService.lastRemoteHash) {
                        if (!mime.startsWith("image/")) {
                            EcosystemClipboardService.lastRemoteText = payload
                        }
                        EcosystemClipboardService.lastRemoteHash = computedHash
                        EcosystemClipboardService.lastObservedLocalClipHash = computedHash
                        if (!mime.startsWith("image/")) {
                            mainHandler.post {
                                try {
                                    val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
                                    cm.setPrimaryClip(ClipData.newPlainText("EcosystemSync", payload))
                                } catch (_: Exception) {
                                    executor.execute {
                                        sendFastInputRequest(FastInputClient.encodeClipSetCommand(payload), 2000)
                                    }
                                }
                            }
                        }
                        val relayJson = QuickActionHelpers.buildClipboardPayload(
                            deviceId = deviceId,
                            timestampMs = obj.optLong("timestamp", System.currentTimeMillis()),
                            text = payload,
                            sha256Hex = computedHash,
                            mimeType = mime
                        )
                        broadcastClipboard(relayJson, excludeDeviceId = sourceDeviceId)
                        if (!sourceDeviceId.startsWith("pc")) {
                            EcosystemClipboardService.relayClipboardFromLocalServer(relayJson)
                        }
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

            "handoff_activity" -> {
                val actType = obj.optString("activity_type", "url")
                val url = obj.optString("url", "").trim()
                val text = obj.optString("text", "")
                val posMs = if (obj.has("position_ms") && !obj.isNull("position_ms")) {
                    obj.optLong("position_ms", 0L).takeIf { it >= 0L }
                } else {
                    null
                }
                if (actType == "url" && HandoffUrlHelper.isSafeWebUrl(url)) {
                    val finalUrl = HandoffUrlHelper.applyTimestamp(url, posMs)
                    mainHandler.post {
                        try {
                            val viewIntent = Intent(Intent.ACTION_VIEW, Uri.parse(finalUrl)).apply {
                                flags = Intent.FLAG_ACTIVITY_NEW_TASK
                            }
                            context.startActivity(viewIntent)
                            if (posMs != null && posMs >= 1000L) {
                                mainHandler.postDelayed({
                                    try {
                                        val snap = EcosystemNotificationListener.queryActiveMediaSnapshotJson(context, "tv")
                                        val curPos = snap?.first?.optLong("position_ms", 0L) ?: 0L
                                        if (curPos < 3000L) {
                                            EcosystemNotificationListener.dispatchMediaTransportAction(context, "seek", posMs)
                                        }
                                    } catch (_: Exception) {
                                    }
                                }, 2800L)
                            }
                        } catch (_: Exception) {
                        }
                    }
                } else if (actType == "text" && text.isNotEmpty()) {
                    mainHandler.post {
                        try {
                            val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
                            cm.setPrimaryClip(android.content.ClipData.newPlainText("Ecosystem Handoff", text))
                        } catch (_: Exception) {
                        }
                    }
                }
            }

            "tv_voice_search" -> {
                val act = obj.optString("action", "")
                val query = obj.optString("query", "").trim()
                val appHint = obj.optString("app_hint", "").ifBlank { null }
                if (act == "submit" && query.isNotEmpty()) {
                    executor.execute {
                        executeDirectVoiceSearchOnTv(query, appHint)
                    }
                }
            }

            "trust_circle_sync" -> {
                security.applyTrustCircleSync(obj)
                forwardToFlutter(raw)
            }

            "theme_sync" -> {
                forwardToFlutter(raw)
            }

            "media_state" -> {
                forwardToFlutter(raw)
            }

            else -> {
                return errorReply("E_UNSUPPORTED_TYPE", "Unsupported message type '$type'")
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

    private fun dispatchTvKey(key: String, longPress: Boolean = false) {
        val code = KEY_MAP[key]
        val fastCmd = if (longPress) "longpress $code" else "key $code"
        if (code != null && sendToFastInput(fastCmd)) {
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

    fun injectRemoteText(text: String) {
        if (text.isEmpty()) return
        val submitEnter = text.endsWith("\n")
        val clean = text.trimEnd('\r', '\n')
        if (clean.isEmpty()) {
            if (submitEnter) sendToFastInput("key 66")
            return
        }
        val isPrintableAscii = clean.all { it.code in 0x20..0x7E }
        if (isPrintableAscii) {
            sendToFastInput("text $clean")
            if (submitEnter) sendToFastInput("key 66")
            return
        }
        // Unicode / Arabic / emoji fallback via TV ClipboardManager + KEYCODE_PASTE (279)
        EcosystemClipboardService.lastRemoteText = clean
        EcosystemClipboardService.sha256Hex(clean.toByteArray(Charsets.UTF_8)).let { h ->
            EcosystemClipboardService.lastRemoteHash = h
            EcosystemClipboardService.lastObservedLocalClipHash = h
        }
        val latch = java.util.concurrent.CountDownLatch(1)
        mainHandler.post {
            try {
                val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
                cm.setPrimaryClip(ClipData.newPlainText("EcosystemText", clean))
            } catch (_: Exception) {
            } finally {
                latch.countDown()
            }
        }
        try {
            latch.await(300L, java.util.concurrent.TimeUnit.MILLISECONDS)
            Thread.sleep(80L)
        } catch (_: InterruptedException) {
        }
        sendToFastInput("key 279")
        if (submitEnter) {
            sendToFastInput("key 66")
        }
    }

    internal fun launchAppOnDevice(pkg: String) {
        executor.execute {
            if (sendFastInputRequest("launch $pkg", 4000) == "OK") {
                return@execute
            }
            mainHandler.post {
                val launch = context.packageManager.getLeanbackLaunchIntentForPackage(pkg)
                    ?: context.packageManager.getLaunchIntentForPackage(pkg)
                if (launch != null) {
                    launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                    try { context.startActivity(launch) } catch (_: Exception) {}
                }
            }
        }
    }

    private fun executeDirectVoiceSearchOnTv(query: String, appHint: String?) {
        val focusReply = sendFastInputRequest("query_focus", 2500)
        var focusedPkg: String? = null
        var inputShown = false
        if (focusReply != null && focusReply.startsWith("FOCUS ")) {
            val parts = focusReply.split(' ')
            focusedPkg = parts.getOrNull(1)?.takeIf { it.isNotBlank() && it != "none" }
            inputShown = parts.getOrNull(2) == "1"
        }

        if (inputShown && appHint.isNullOrBlank()) {
            injectRemoteText(query)
            sendToFastInput("key 66")
            return
        }

        val effectiveHint = appHint ?: focusedPkg
        val (targetStr, targetPkg) = VoiceSearchPolicy.buildDirectTvSearchUri(effectiveHint, query)
        val b64Query = android.util.Base64.encodeToString(
            query.toByteArray(Charsets.UTF_8),
            android.util.Base64.NO_WRAP
        )

        if (targetPkg != null) {
            if (sendFastInputRequest("view $targetPkg $targetStr", 3500) == "OK") {
                return
            }
            if (targetPkg == "com.google.android.youtube.tv" &&
                sendFastInputRequest("search MEDIA_PLAY_FROM_SEARCH $targetPkg $b64Query", 3500) == "OK"
            ) {
                return
            }
        } else {
            if (sendFastInputRequest("search GOOGLE_SEARCH com.google.android.katniss $b64Query", 3500) == "OK") {
                return
            }
            if (sendFastInputRequest("search GLOBAL_SEARCH com.google.android.katniss $b64Query", 3500) == "OK") {
                return
            }
            val (ytUri, ytPkg) = VoiceSearchPolicy.buildDirectTvSearchUri("youtube", query)
            if (ytPkg != null && sendFastInputRequest("view $ytPkg $ytUri", 3500) == "OK") {
                return
            }
        }

        mainHandler.post {
            if (targetPkg != null) {
                try {
                    val intent = Intent(Intent.ACTION_VIEW, Uri.parse(targetStr)).apply {
                        setPackage(targetPkg)
                        addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                    }
                    context.startActivity(intent)
                    return@post
                } catch (_: Exception) {}
            }

            val katnissIntents = listOf(
                Intent("com.google.android.googlequicksearchbox.GOOGLE_SEARCH").apply {
                    setPackage("com.google.android.katniss")
                    putExtra("query", query)
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                },
                Intent("android.search.action.GLOBAL_SEARCH").apply {
                    setPackage("com.google.android.katniss")
                    putExtra("query", query)
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                }
            )
            for (intent in katnissIntents) {
                try {
                    context.startActivity(intent)
                    return@post
                } catch (_: Exception) {}
            }

            try {
                val (ytUri, ytPkg) = VoiceSearchPolicy.buildDirectTvSearchUri("youtube", query)
                val ytIntent = Intent(Intent.ACTION_VIEW, Uri.parse(ytUri)).apply {
                    setPackage(ytPkg)
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                }
                context.startActivity(ytIntent)
                return@post
            } catch (_: Exception) {}

            executor.execute {
                injectRemoteText(query)
                sendToFastInput("key 66")
            }
        }
    }

    private data class FastConn(
        val socket: Socket,
        val reader: java.io.BufferedReader,
        val writer: PrintWriter
    )

    private fun openAuthenticatedFastInput(timeoutMs: Int): FastConn {
        val s = Socket("127.0.0.1", FAST_INPUT_TCP_PORT)
        s.tcpNoDelay = true
        s.soTimeout = timeoutMs
        val reader = s.getInputStream().bufferedReader(Charsets.UTF_8)
        val writer = PrintWriter(java.io.OutputStreamWriter(s.getOutputStream(), Charsets.UTF_8), true)
        val banner = reader.readLine() ?: throw IllegalStateException("FastInput EOF")
        if (banner.startsWith("READY_AUTH_REQUIRED")) {
            writer.println("auth ${security.getOrCreateFastInputToken()}")
            val authResp = reader.readLine()
            if (authResp != "OK") {
                try { s.close() } catch (_: Exception) {}
                throw SecurityException("FastInputDaemon auth rejected: $authResp")
            }
        }
        return FastConn(s, reader, writer)
    }

    private fun closeFastWriteLocked() {
        try { fastWriteReader?.close() } catch (_: Exception) {}
        try { fastWriteWriter?.close() } catch (_: Exception) {}
        try { fastWriteSocket?.close() } catch (_: Exception) {}
        fastWriteSocket = null
        fastWriteReader = null
        fastWriteWriter = null
    }

    private fun closeFastReqLocked() {
        try { fastReqReader?.close() } catch (_: Exception) {}
        try { fastReqWriter?.close() } catch (_: Exception) {}
        try { fastReqSocket?.close() } catch (_: Exception) {}
        fastReqSocket = null
        fastReqReader = null
        fastReqWriter = null
    }

    private fun ensureFastWriteLocked(): PrintWriter {
        val sock = fastWriteSocket
        val w = fastWriteWriter
        if (sock != null && !sock.isClosed && w != null) {
            return w
        }
        val conn = openAuthenticatedFastInput(1500)
        fastWriteSocket = conn.socket
        fastWriteReader = conn.reader
        fastWriteWriter = conn.writer
        return conn.writer
    }

    private fun ensureFastReqLocked(timeoutMs: Int): Pair<java.io.BufferedReader, PrintWriter> {
        val sock = fastReqSocket
        val r = fastReqReader
        val w = fastReqWriter
        if (sock != null && !sock.isClosed && r != null && w != null) {
            return r to w
        }
        val conn = openAuthenticatedFastInput(timeoutMs)
        fastReqSocket = conn.socket
        fastReqReader = conn.reader
        fastReqWriter = conn.writer
        return conn.reader to conn.writer
    }

    private fun sendFastInputRequest(command: String, timeoutMs: Int = 3000): String? {
        synchronized(fastReqLock) {
            for (attempt in 0..1) {
                try {
                    val (reader, writer) = ensureFastReqLocked(timeoutMs)
                    fastReqSocket?.soTimeout = timeoutMs
                    writer.println(command)
                    if (writer.checkError()) {
                        throw java.io.IOException("FastInput req write error")
                    }
                    val line = reader.readLine()
                    fastReqSocket?.soTimeout = 1500
                    if (line != null) {
                        return line
                    }
                } catch (e: Exception) {
                    if (attempt == 1) {
                        Log.w(TAG, "FastInput request failed ($command): ${e.message}")
                    }
                }
                closeFastReqLocked()
            }
        }
        return null
    }

    private fun sendToFastInput(command: String): Boolean {
        synchronized(fastWriteLock) {
            for (attempt in 0..1) {
                try {
                    val writer = ensureFastWriteLocked()
                    writer.println(command)
                    if (!writer.checkError()) {
                        return true
                    }
                } catch (e: Exception) {
                    if (attempt == 1) {
                        Log.w(TAG, "FastInput write failed: ${e.message}")
                    }
                }
                closeFastWriteLocked()
            }
        }
        return false
    }

    // --- Encrypted File Storage Helpers (legacy :8901 HTTP file routes removed in v0.5.0) ---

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
        if (length < 0 || length > 1024L * 1024L) return null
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
