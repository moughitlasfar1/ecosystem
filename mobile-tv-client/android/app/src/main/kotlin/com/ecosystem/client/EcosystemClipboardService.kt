package com.ecosystem.client

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.app.UiModeManager
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit

/**
 * Authenticated, Encrypted Decentralized Ecosystem Background Service (`connectedDevice` FGS).
 *
 * - On **Android TV**: runs hardened `LocalPeerServer` (`:8900` Mutual-Auth X25519+ChaCha20-Poly1305 WS
 *   + `:8901` Bearer-authenticated HTTP File Server + mDNS `_ecosystem._tcp`).
 * - On **Phone & TV**: verifies server Ed25519 identity (against pinned server public key), establishes
 *   an encrypted ChaCha20-Poly1305 AEAD channel, signs `channel_binding`, and encrypts all clipboard
 *   and notification frames on the wire.
 */
class EcosystemClipboardService : Service() {
    companion object {
        private const val CHANNEL_ID = "ecosystem_background_link"
        private const val NOTIFICATION_ID = 8900
        const val PREFS_NAME = "ecosystem_link_prefs"
        const val KEY_DEVICE_ID = "device_id"

        @Volatile
        var lastRemoteText: String? = null

        @Volatile
        private var instance: EcosystemClipboardService? = null

        fun sendRawJson(json: String): Boolean {
            return instance?.broadcastToAllPeers(json) ?: false
        }

        fun currentDeviceId(context: Context): String {
            return context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                .getString(KEY_DEVICE_ID, "android-peer") ?: "android-peer"
        }

        fun getLocalServerInfo(context: Context): Map<String, Any> {
            val sec = instance?.securityStore ?: DeviceSecurityStore(context)
            return mapOf(
                "pairingOpen" to sec.policy.isPairingOpen(),
                "pairingRemainingSecs" to sec.policy.pairingRemainingSecs(),
                "pin" to (sec.policy.currentPinOrNull() ?: ""),
                "fingerprint" to sec.fingerprint(),
                "publicKey" to sec.publicKeyBase64(),
                "fastInputTokenPath" to File(context.filesDir, "fast_input.token").absolutePath
            )
        }

        fun enableLocalPairing(context: Context): String {
            val sec = instance?.securityStore ?: DeviceSecurityStore(context)
            val pin = sec.policy.enablePairingMode()
            instance?.refreshStatusNotification()
            return pin
        }

        fun disableLocalPairing(context: Context) {
            val sec = instance?.securityStore ?: DeviceSecurityStore(context)
            sec.policy.disablePairingMode()
            instance?.refreshStatusNotification()
        }

        fun revokeLocalPeer(context: Context, peerDeviceId: String): Boolean {
            val sec = instance?.securityStore ?: DeviceSecurityStore(context)
            return sec.revokePeer(peerDeviceId)
        }

        fun savePinnedServerKey(context: Context, serverDeviceId: String, serverPublicKeyB64: String) {
            val sec = instance?.securityStore ?: DeviceSecurityStore(context)
            sec.savePinnedServerKey(serverDeviceId, serverPublicKeyB64)
        }

        fun syncIdentity(context: Context, deviceId: String, privateSeedB64: String?) {
            context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                .edit()
                .putString(KEY_DEVICE_ID, deviceId)
                .apply()
            if (!privateSeedB64.isNullOrBlank()) {
                val sec = instance?.securityStore ?: DeviceSecurityStore(context)
                sec.setSeedBase64(privateSeedB64)
            }
        }

        fun savePeerConfig(
            context: Context,
            role: String,
            wsUrl: String,
            host: String,
            port: Int,
            deviceId: String,
            peerName: String,
            privateSeedB64: String? = null
        ) {
            syncIdentity(context, deviceId, privateSeedB64)
            val keyRole = if (role == "tv") "tv" else "pc"
            context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                .edit()
                .putString(KEY_DEVICE_ID, deviceId)
                .putString("${keyRole}_ws_url", wsUrl)
                .putString("${keyRole}_host", host)
                .putInt("${keyRole}_port", port)
                .putString("${keyRole}_name", peerName)
                .apply()

            val intent = Intent(context, EcosystemClipboardService::class.java)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                context.startForegroundService(intent)
            } else {
                context.startService(intent)
            }
            instance?.reconnectRole(keyRole)
        }

        fun getSavedPeer(context: Context, role: String): Map<String, Any>? {
            val keyRole = if (role == "tv") "tv" else "pc"
            val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            val host = prefs.getString("${keyRole}_host", null)
                ?: if (keyRole == "pc") prefs.getString("host", null) else null
            if (host.isNullOrBlank()) return null
            val port = prefs.getInt("${keyRole}_port", prefs.getInt("port", 8900))
            val name = prefs.getString("${keyRole}_name", null)
                ?: prefs.getString("peer_name", null)
                ?: if (keyRole == "tv") "Android TV" else "PC Hub"
            return mapOf(
                "role" to keyRole,
                "host" to host,
                "port" to port,
                "peerName" to name
            )
        }
    }

    private data class PeerSocketState(
        @Volatile var socket: WebSocket? = null,
        @Volatile var connected: Boolean = false,
        @Volatile var authenticated: Boolean = false,
        @Volatile var channel: SecureChannelKt? = null,
        @Volatile var currentUrl: String? = null,
        @Volatile var peerName: String = "",
        var retryDelayMs: Long = 2000L,
        var retryRunnable: Runnable? = null
    )

    private lateinit var clipboardManager: ClipboardManager
    private lateinit var securityStore: DeviceSecurityStore
    private val mainHandler = Handler(Looper.getMainLooper())
    private val httpClient = OkHttpClient.Builder()
        .pingInterval(15, TimeUnit.SECONDS)
        .retryOnConnectionFailure(true)
        .build()

    private val peers = ConcurrentHashMap<String, PeerSocketState>()
    private var localServer: LocalPeerServer? = null
    private var multicastLock: WifiManager.MulticastLock? = null
    private var wifiLock: WifiManager.WifiLock? = null
    private var wakeLock: PowerManager.WakeLock? = null
    private val wakeRenewRunnable = object : Runnable {
        override fun run() {
            val hasActive = peers.values.any { it.connected } || localServer != null
            if (hasActive) {
                acquireNetworkLocks()
                mainHandler.postDelayed(this, 8 * 60 * 1000L)
            } else {
                releaseNetworkLocks()
            }
        }
    }

    private fun acquireNetworkLocks() {
        try {
            val wm = applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
            if (multicastLock == null) {
                multicastLock = wm.createMulticastLock("ecosystem:mdns").apply {
                    setReferenceCounted(false)
                }
            }
            if (multicastLock?.isHeld == false) multicastLock?.acquire()

            if (wifiLock == null) {
                val mode = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    WifiManager.WIFI_MODE_FULL_LOW_LATENCY
                } else {
                    @Suppress("DEPRECATION")
                    WifiManager.WIFI_MODE_FULL_HIGH_PERF
                }
                wifiLock = wm.createWifiLock(mode, "ecosystem:lowlatency").apply {
                    setReferenceCounted(false)
                }
            }
            if (wifiLock?.isHeld == false) wifiLock?.acquire()

            val pm = getSystemService(Context.POWER_SERVICE) as PowerManager
            if (wakeLock == null) {
                wakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "ecosystem:mesh").apply {
                    setReferenceCounted(false)
                }
            }
            wakeLock?.acquire(10 * 60 * 1000L) // Timed 10-min partial WakeLock renewed while active
        } catch (_: Exception) {
        }
    }

    private fun releaseNetworkLocks() {
        try { if (multicastLock?.isHeld == true) multicastLock?.release() } catch (_: Exception) {}
        try { if (wifiLock?.isHeld == true) wifiLock?.release() } catch (_: Exception) {}
        try { if (wakeLock?.isHeld == true) wakeLock?.release() } catch (_: Exception) {}
    }

    private val clipListener = ClipboardManager.OnPrimaryClipChangedListener {
        val clip = clipboardManager.primaryClip ?: return@OnPrimaryClipChangedListener
        if (clip.itemCount == 0) return@OnPrimaryClipChangedListener
        val text = clip.getItemAt(0).coerceToText(this)?.toString() ?: return@OnPrimaryClipChangedListener
        if (text.isEmpty() || text == lastRemoteText) return@OnPrimaryClipChangedListener

        val payload = JSONObject()
            .put("type", "clipboard_sync")
            .put("device_id", currentDeviceId(this))
            .put("timestamp", System.currentTimeMillis())
            .put("mime_type", "text/plain")
            .put("payload", text)
            .toString()

        broadcastToAllPeers(payload)
    }

    private fun isRunningOnTv(): Boolean {
        val uiMode = getSystemService(Context.UI_MODE_SERVICE) as UiModeManager
        return uiMode.currentModeType == Configuration.UI_MODE_TYPE_TELEVISION ||
            packageManager.hasSystemFeature(PackageManager.FEATURE_LEANBACK)
    }

    override fun onCreate() {
        super.onCreate()
        instance = this
        securityStore = DeviceSecurityStore(this)
        ensureNotificationChannel()
        startForeground(NOTIFICATION_ID, buildNotification("Encrypted mesh ready"))
        clipboardManager = getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        clipboardManager.addPrimaryClipChangedListener(clipListener)

        if (isRunningOnTv()) {
            val tvId = currentDeviceId(this)
            localServer = LocalPeerServer(this, tvId, securityStore, "tv").also { it.start() }
            updateNotification("TV Peer Server active (Encrypted :8900)")
        }

        connectRole("pc")
        if (!isRunningOnTv()) {
            connectRole("tv")
        }
        acquireNetworkLocks()
        mainHandler.postDelayed(wakeRenewRunnable, 8 * 60 * 1000L)
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        acquireNetworkLocks()
        connectRole("pc")
        if (!isRunningOnTv()) {
            connectRole("tv")
        }
        return START_STICKY
    }

    override fun onTimeout(startId: Int, fgsType: Int) {
        releaseNetworkLocks()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
            stopForeground(STOP_FOREGROUND_DETACH)
        }
        updateNotification("Background link paused by Android — Tap to resume")
        stopSelf(startId)
    }

    override fun onTaskRemoved(rootIntent: Intent?) {
        val restart = Intent(applicationContext, EcosystemClipboardService::class.java)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            try {
                applicationContext.startForegroundService(restart)
            } catch (_: Exception) {
            }
        } else {
            applicationContext.startService(restart)
        }
        super.onTaskRemoved(rootIntent)
    }

    override fun onDestroy() {
        mainHandler.removeCallbacks(wakeRenewRunnable)
        releaseNetworkLocks()
        localServer?.stop()
        localServer = null
        clipboardManager.removePrimaryClipChangedListener(clipListener)
        for (state in peers.values) {
            state.retryRunnable?.let { mainHandler.removeCallbacks(it) }
            state.socket?.close(1000, "Service stopped")
        }
        peers.clear()
        instance = null
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    fun reconnectRole(role: String) {
        val state = peers.computeIfAbsent(role) { PeerSocketState() }
        state.retryRunnable?.let { mainHandler.removeCallbacks(it) }
        state.socket?.cancel()
        state.socket = null
        state.connected = false
        state.authenticated = false
        state.channel = null
        state.retryDelayMs = 2000L
        connectRole(role)
    }

    private fun connectRole(role: String) {
        val prefs = getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
        val wsUrl = prefs.getString("${role}_ws_url", null)
            ?: if (role == "pc") prefs.getString("ws_url", null) else null
        val peerName = prefs.getString("${role}_name", null)
            ?: if (role == "tv") "Android TV" else "PC Hub"

        if (wsUrl.isNullOrBlank()) return

        val state = peers.computeIfAbsent(role) { PeerSocketState() }
        if (state.connected && state.currentUrl == wsUrl) return

        state.currentUrl = wsUrl
        state.peerName = peerName
        state.authenticated = false
        state.channel = null
        state.socket?.cancel()

        val request = Request.Builder().url(wsUrl).build()
        state.socket = httpClient.newWebSocket(request, object : WebSocketListener() {
            override fun onOpen(webSocket: WebSocket, response: Response) {
                state.connected = true
                state.authenticated = false
                state.channel = null
                state.retryDelayMs = 2000L
                refreshStatusNotification()
            }

            override fun onMessage(webSocket: WebSocket, text: String) {
                handleInboundMessage(webSocket, state, text)
            }

            override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                state.connected = false
                state.authenticated = false
                state.channel = null
                refreshStatusNotification()
                scheduleReconnect(role, state)
            }

            override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                state.connected = false
                state.authenticated = false
                state.channel = null
                refreshStatusNotification()
                scheduleReconnect(role, state)
            }
        })
    }

    private fun scheduleReconnect(role: String, state: PeerSocketState) {
        state.retryRunnable?.let { mainHandler.removeCallbacks(it) }
        val r = Runnable { connectRole(role) }
        state.retryRunnable = r
        mainHandler.postDelayed(r, state.retryDelayMs)
        state.retryDelayMs = (state.retryDelayMs * 2).coerceAtMost(15000L)
    }

    private fun refreshStatusNotification() {
        val activeNames = peers.values.filter { it.authenticated }.map { it.peerName }
        val text = when {
            activeNames.isNotEmpty() -> "Encrypted link: ${activeNames.joinToString(" • ")}"
            isRunningOnTv() && securityStore.policy.isPairingOpen() ->
                "TV Pairing Open (PIN: ${securityStore.policy.currentPinOrNull() ?: ""})"
            isRunningOnTv() -> "TV Peer Server active (Encrypted :8900)"
            else -> "Searching for paired devices..."
        }
        updateNotification(text)
    }

    private fun sendEncrypted(ws: WebSocket, ch: SecureChannelKt, plaintextJson: String): Boolean {
        val (counter, ct) = ch.encryptText(plaintextJson)
        val frame = JSONObject()
            .put("type", "encrypted_frame")
            .put("device_id", currentDeviceId(this))
            .put("timestamp", System.currentTimeMillis())
            .put("counter", counter)
            .put("ciphertext", ct)
            .toString()
        return ws.send(frame)
    }

    private fun broadcastToAllPeers(json: String): Boolean {
        var sentAny = false
        for (state in peers.values) {
            val ws = state.socket
            val ch = state.channel
            if (state.connected && state.authenticated && ws != null && ch != null) {
                if (sendEncrypted(ws, ch, json)) {
                    sentAny = true
                }
            }
        }
        return sentAny
    }

    private fun handleInboundMessage(ws: WebSocket, state: PeerSocketState, raw: String) {
        try {
            val outer = JSONObject(raw)
            val outerType = outer.optString("type")

            if (outerType == "auth_challenge") {
                val serverId = outer.optString("device_id", "")
                val srvNonce = CryptoPrimitives.decodeBase64(outer.optString("nonce", "")) ?: return
                val srvEph = CryptoPrimitives.decodeBase64(outer.optString("ephemeral_pubkey", "")) ?: return
                val srvPubB64 = outer.optString("server_pubkey", "")
                val srvPub = CryptoPrimitives.decodeBase64(srvPubB64) ?: return
                val srvSig = outer.optString("server_signature", "")

                // Mutual authentication: require pinned server Ed25519 key + valid signature (with v1.1 hello hash)!
                val pinned = securityStore.getPinnedServerKey(serverId)
                if (pinned == null || !CryptoPrimitives.constantTimeEquals(pinned, srvPubB64)) {
                    ws.close(4003, "Unpinned server identity")
                    return
                }
                val srvProto = outer.optJSONObject("proto")
                val srvCapsArr = outer.optJSONArray("caps")
                val srvHelloHash = if (srvProto != null && srvCapsArr != null) {
                    val srvCaps = (0 until srvCapsArr.length()).map { srvCapsArr.getString(it) }
                    CryptoPrimitives.helloCapsHash(
                        srvProto.optInt("major", 1),
                        srvProto.optInt("minor", 0),
                        srvCaps
                    )
                } else {
                    null
                }
                val transcript = CryptoPrimitives.serverHandshakeTranscript(
                    serverId, srvNonce, srvEph, srvHelloHash
                )
                if (!CryptoPrimitives.ed25519Verify(srvPubB64, transcript, srvSig)) {
                    ws.close(4003, "Invalid server handshake signature")
                    return
                }

                val myCaps = listOf("cast", "clipboard", "files.v2", "input", "notifications")
                val cliHelloHash = if (srvHelloHash != null) {
                    CryptoPrimitives.helloCapsHash(1, 1, myCaps)
                } else {
                    null
                }

                val cliEph = EphemeralKeypairKt.generate()
                val cliNonce = CryptoPrimitives.generateNonce()
                val kex = JSONObject()
                    .put("type", "key_exchange")
                    .put("device_id", currentDeviceId(this))
                    .put("timestamp", System.currentTimeMillis())
                    .put("ephemeral_pubkey", cliEph.publicBase64())
                    .put("client_nonce", CryptoPrimitives.encodeBase64(cliNonce))
                    .put("proto", JSONObject().put("major", 1).put("minor", 1))
                    .put("caps", JSONArray(myCaps))
                    .put("app_version", "0.5.0")
                    .toString()
                ws.send(kex)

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
                state.channel = ch

                // Sign channel_binding inside the encrypted AEAD channel
                val sig = securityStore.signBytes(ch.channelBinding)
                val authResp = JSONObject()
                    .put("type", "auth_response")
                    .put("device_id", currentDeviceId(this))
                    .put("timestamp", System.currentTimeMillis())
                    .put("signature", sig)
                    .toString()
                sendEncrypted(ws, ch, authResp)
                return
            }

            if (outerType != "encrypted_frame") return
            val ch = state.channel ?: return
            val decrypted = ch.decryptText(outer.optLong("counter", -1L), outer.optString("ciphertext", ""))
            val obj = JSONObject(decrypted)

            when (obj.optString("type")) {
                "auth_result" -> {
                    state.authenticated = obj.optBoolean("authenticated", false)
                    refreshStatusNotification()
                }

                "clipboard_sync" -> {
                    if (!state.authenticated) return
                    val payload = obj.optString("payload", "")
                    if (payload.isNotEmpty() && payload != lastRemoteText) {
                        lastRemoteText = payload
                        mainHandler.post {
                            clipboardManager.setPrimaryClip(
                                ClipData.newPlainText("EcosystemSync", payload)
                            )
                        }
                    }
                }

                "launch_app" -> {
                    if (!state.authenticated) return
                    val pkg = obj.optString("package_name", "")
                    if (pkg.isNotEmpty() && pkg.contains('.') &&
                        pkg.all { it.isLetterOrDigit() || it == '.' || it == '_' }
                    ) {
                        mainHandler.post {
                            val launch = packageManager.getLeanbackLaunchIntentForPackage(pkg)
                                ?: packageManager.getLaunchIntentForPackage(pkg)
                            if (launch != null) {
                                launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                                startActivity(launch)
                            }
                        }
                    }
                }
            }
        } catch (_: Exception) {
        }
    }

    private fun ensureNotificationChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val channel = NotificationChannel(
                CHANNEL_ID,
                "Ecosystem Persistent Mesh",
                NotificationManager.IMPORTANCE_LOW
            )
            val manager = getSystemService(NotificationManager::class.java)
            manager.createNotificationChannel(channel)
        }
    }

    private fun updateNotification(text: String) {
        mainHandler.post {
            val manager = getSystemService(NotificationManager::class.java)
            manager.notify(NOTIFICATION_ID, buildNotification(text))
        }
    }

    private fun buildNotification(contentText: String): Notification {
        val openIntent = Intent(this, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_NEW_TASK
        }
        val pending = PendingIntent.getActivity(
            this,
            0,
            openIntent,
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        )

        val builder = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            Notification.Builder(this, CHANNEL_ID)
        } else {
            @Suppress("DEPRECATION")
            Notification.Builder(this)
        }
        return builder
            .setContentTitle("Ecosystem Mesh")
            .setContentText(contentText)
            .setSmallIcon(android.R.drawable.stat_notify_sync)
            .setContentIntent(pending)
            .setOngoing(true)
            .build()
    }
}
