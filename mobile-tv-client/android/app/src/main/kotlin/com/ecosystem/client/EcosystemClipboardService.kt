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
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import org.json.JSONObject
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit

/**
 * Decentralized 24/7 Ecosystem Background Service (`stopWithTask=false`, `START_STICKY`).
 *
 * - On **Android TV**: runs `LocalPeerServer` (`:8900` WS + `:8901` HTTP File Server + mDNS `_ecosystem._tcp`)
 *   so your Phone can discover, control, notify, cast, and send files directly to your TV even when the PC is OFF!
 * - On **Phone & TV**: maintains independent persistent WebSocket links to every saved peer (`pc` and `tv`),
 *   broadcasting clipboard and notifications directly to whichever devices are currently powered on.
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

        fun savePeerConfig(
            context: Context,
            role: String,
            wsUrl: String,
            host: String,
            port: Int,
            deviceId: String,
            peerName: String
        ) {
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
        @Volatile var currentUrl: String? = null,
        @Volatile var peerName: String = "",
        var retryDelayMs: Long = 2000L,
        var retryRunnable: Runnable? = null
    )

    private lateinit var clipboardManager: ClipboardManager
    private val mainHandler = Handler(Looper.getMainLooper())
    private val httpClient = OkHttpClient.Builder()
        .pingInterval(15, TimeUnit.SECONDS)
        .retryOnConnectionFailure(true)
        .build()

    private val peers = ConcurrentHashMap<String, PeerSocketState>()
    private var localServer: LocalPeerServer? = null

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
        ensureNotificationChannel()
        startForeground(NOTIFICATION_ID, buildNotification("Mesh ready"))
        clipboardManager = getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        clipboardManager.addPrimaryClipChangedListener(clipListener)

        if (isRunningOnTv()) {
            val tvId = currentDeviceId(this)
            localServer = LocalPeerServer(this, tvId, "tv").also { it.start() }
            updateNotification("TV Peer Server active (:8900 / :8901)")
        }

        connectRole("pc")
        if (!isRunningOnTv()) {
            connectRole("tv")
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        connectRole("pc")
        if (!isRunningOnTv()) {
            connectRole("tv")
        }
        return START_STICKY
    }

    override fun onTaskRemoved(rootIntent: Intent?) {
        val restart = Intent(applicationContext, EcosystemClipboardService::class.java)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            applicationContext.startForegroundService(restart)
        } else {
            applicationContext.startService(restart)
        }
        super.onTaskRemoved(rootIntent)
    }

    override fun onDestroy() {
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
        state.socket?.cancel()

        val request = Request.Builder().url(wsUrl).build()
        state.socket = httpClient.newWebSocket(request, object : WebSocketListener() {
            override fun onOpen(ws: WebSocket, response: Response) {
                state.connected = true
                state.retryDelayMs = 2000L
                refreshStatusNotification()
            }

            override fun onMessage(ws: WebSocket, text: String) {
                handleInboundMessage(text)
            }

            override fun onFailure(ws: WebSocket, t: Throwable, response: Response?) {
                state.connected = false
                refreshStatusNotification()
                scheduleReconnect(role, state)
            }

            override fun onClosed(ws: WebSocket, code: Int, reason: String) {
                state.connected = false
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
        val activeNames = peers.values.filter { it.connected }.map { it.peerName }
        val text = when {
            activeNames.isNotEmpty() -> "Linked: ${activeNames.joinToString(" • ")}"
            isRunningOnTv() -> "TV Peer Server active (waiting for Phone or PC)"
            else -> "Searching for online devices..."
        }
        updateNotification(text)
    }

    private fun broadcastToAllPeers(json: String): Boolean {
        var sentAny = false
        for (state in peers.values) {
            if (state.connected) {
                if (state.socket?.send(json) == true) {
                    sentAny = true
                }
            }
        }
        return sentAny
    }

    private fun handleInboundMessage(raw: String) {
        try {
            val obj = JSONObject(raw)
            when (obj.optString("type")) {
                "clipboard_sync" -> {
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
                    val pkg = obj.optString("package_name", "")
                    if (pkg.isNotEmpty()) {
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
