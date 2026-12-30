package com.ecosystem.client

import android.Manifest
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
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.media.AudioManager
import android.net.ConnectivityManager
import android.net.Network
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.BatteryManager
import android.os.Build
import android.os.Environment
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import android.os.StatFs
import android.util.Base64
import android.util.DisplayMetrics
import android.util.Log
import android.view.KeyEvent
import android.view.WindowManager
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.FileOutputStream
import java.security.MessageDigest
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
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
        private const val HANDOFF_CHANNEL_ID = "ecosystem_handoff"
        private const val NOTIFICATION_ID = 8900
        private const val HANDOFF_NOTIFICATION_BASE_ID = 8950
        private const val MAX_CLIPBOARD_IMAGE_B64 = 512 * 1024
        const val PREFS_NAME = "ecosystem_link_prefs"
        const val KEY_DEVICE_ID = "device_id"
        const val KEY_TRUSTED_WIFI_ONLY = "trusted_wifi_only"
        const val KEY_TRUSTED_WIFI_SSIDS = "trusted_wifi_ssids"
        const val KEY_LAST_ACTIVE_TAB = "last_active_tab"
        const val KEY_UNIVERSAL_CONTROL_OPT_IN = "universal_control_opt_in"
        const val KEY_ACTIVE_REMOTE_TARGET = "active_remote_target"
        const val EXTRA_BOOT_START = "ecosystem_boot_start"

        @Volatile
        var lastRemoteText: String? = null

        @Volatile
        var lastRemoteHash: String? = null

        @Volatile
        var lastObservedLocalClipHash: String? = null

        @Volatile
        var activeRemoteTarget: String = "pc"

        @Volatile
        var bootLaunchInProgress: Boolean = false

        fun sha256Hex(bytes: ByteArray): String {
            val md = MessageDigest.getInstance("SHA-256")
            return md.digest(bytes).joinToString("") { "%02x".format(it) }
        }

        fun relayClipboardFromLocalServer(rawJson: String): Boolean {
            return instance?.broadcastClipboardToMesh(
                json = rawJson,
                excludeState = null,
                relayToLocalServer = false
            ) ?: false
        }

        @Volatile
        private var instance: EcosystemClipboardService? = null

        fun isUniversalControlOptIn(context: Context): Boolean {
            return context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                .getBoolean(KEY_UNIVERSAL_CONTROL_OPT_IN, false)
        }

        fun setUniversalControlOptIn(context: Context, enabled: Boolean): Boolean {
            context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                .edit()
                .putBoolean(KEY_UNIVERSAL_CONTROL_OPT_IN, enabled)
                .apply()
            if (!enabled) {
                EcosystemAccessibilityService.disableActiveService()
            }
            return enabled
        }

        fun getActiveRemoteTarget(context: Context): String {
            val stored = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                .getString(KEY_ACTIVE_REMOTE_TARGET, null)
            val resolved = if (stored == "tv") "tv" else if (stored == "pc") "pc" else activeRemoteTarget
            activeRemoteTarget = resolved
            return resolved
        }

        fun setActiveRemoteTarget(context: Context, target: String) {
            val clean = if (target == "tv") "tv" else "pc"
            activeRemoteTarget = clean
            context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                .edit()
                .putString(KEY_ACTIVE_REMOTE_TARGET, clean)
                .apply()
            EcosystemWidgetProvider.refreshAllWidgets(context)
        }

        fun hasAuthenticatedPeer(target: String? = null): Boolean {
            val svc = instance ?: return false
            return when (target) {
                "tv" -> {
                    val tv = svc.peers["tv"]
                    val pc = svc.peers["pc"]
                    (tv?.connected == true && tv.authenticated) ||
                        (pc?.connected == true && pc.authenticated)
                }
                "pc" -> {
                    val pc = svc.peers["pc"]
                    pc?.connected == true && pc.authenticated
                }
                else -> svc.peers.values.any { it.connected && it.authenticated }
            }
        }

        fun connectedPeerLabel(target: String): String? {
            val svc = instance ?: return null
            val clean = if (target == "tv") "tv" else "pc"
            val direct = svc.peers[clean]
            if (direct != null && direct.connected && direct.authenticated) {
                return direct.peerName
            }
            if (clean == "tv") {
                val pc = svc.peers["pc"]
                if (pc != null && pc.connected && pc.authenticated) {
                    return "${pc.peerName} (Relay)"
                }
            }
            return null
        }

        fun requestQuickTilesRefresh(context: Context) {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.N) return
            val appCtx = context.applicationContext
            val tileClasses = listOf(
                QuickRemoteTileService::class.java,
                SendClipboardTileService::class.java,
                TvMuteTileService::class.java,
                FindPcTileService::class.java
            )
            for (cls in tileClasses) {
                try {
                    android.service.quicksettings.TileService.requestListeningState(
                        appCtx,
                        android.content.ComponentName(appCtx, cls)
                    )
                } catch (_: Exception) {
                }
            }
        }

        fun sendMediaControl(
            context: Context,
            action: String,
            volume: Float? = null,
            target: String? = null
        ): Boolean {
            val resolvedTarget = (target ?: getActiveRemoteTarget(context)).let {
                if (it == "tv") "tv" else "pc"
            }
            val svc = instance
            val peer = if (svc == null) {
                null
            } else if (resolvedTarget == "tv") {
                val directTv = svc.peers["tv"]
                if (directTv != null && directTv.connected && directTv.authenticated &&
                    directTv.socket != null && directTv.channel != null
                ) {
                    directTv
                } else {
                    svc.peers["pc"]
                }
            } else {
                svc.peers["pc"]
            }
            val ws = peer?.socket
            val ch = peer?.channel
            if (svc != null && peer != null && peer.connected && peer.authenticated &&
                ws != null && ch != null
            ) {
                val payload = QuickActionHelpers.buildMediaControlPayload(
                    deviceId = currentDeviceId(context),
                    timestampMs = System.currentTimeMillis(),
                    action = action,
                    volume = volume,
                    target = resolvedTarget
                )
                if (svc.sendEncrypted(ws, ch, payload)) return true
            }
            return MainActivity.dispatchNativeControlAction(
                mapOf(
                    "kind" to "media_control",
                    "action" to action,
                    "volume" to volume?.toDouble(),
                    "target" to resolvedTarget
                )
            )
        }

        private fun resolveDispatchPeer(
            svc: EcosystemClipboardService,
            resolvedTarget: String
        ): PeerSocketState? {
            return if (resolvedTarget == "tv") {
                val directTv = svc.peers["tv"]
                if (directTv != null && directTv.connected && directTv.authenticated &&
                    directTv.socket != null && directTv.channel != null
                ) {
                    directTv
                } else {
                    svc.peers["pc"]
                }
            } else {
                svc.peers["pc"]
            }
        }

        private fun sendTargetedControlPayload(
            context: Context,
            target: String?,
            buildPayload: (resolvedTarget: String, deviceId: String, nowMs: Long) -> String?
        ): Boolean {
            val resolvedTarget = (target ?: getActiveRemoteTarget(context)).let {
                if (it == "tv") "tv" else "pc"
            }
            val svc = instance ?: return false
            val peer = resolveDispatchPeer(svc, resolvedTarget) ?: return false
            val ws = peer.socket ?: return false
            val ch = peer.channel ?: return false
            if (!peer.connected || !peer.authenticated) return false
            val payload = buildPayload(resolvedTarget, currentDeviceId(context), System.currentTimeMillis())
                ?: return false
            return svc.sendEncrypted(ws, ch, payload)
        }

        fun sendMouseMove(
            context: Context,
            dx: Float,
            dy: Float,
            target: String? = null
        ): Boolean {
            val resolvedTarget = (target ?: getActiveRemoteTarget(context)).let {
                if (it == "tv") "tv" else "pc"
            }
            if (sendTargetedControlPayload(context, resolvedTarget) { t, devId, nowMs ->
                    QuickActionHelpers.buildMouseMovePayload(devId, nowMs, dx, dy, target = t)
                }
            ) {
                return true
            }
            return MainActivity.dispatchNativeControlAction(
                mapOf(
                    "kind" to "mouse_move",
                    "dx" to dx.toDouble(),
                    "dy" to dy.toDouble(),
                    "target" to resolvedTarget
                )
            )
        }

        fun sendMouseClick(
            context: Context,
            button: String,
            state: String = "click",
            target: String? = null
        ): Boolean {
            val resolvedTarget = (target ?: getActiveRemoteTarget(context)).let {
                if (it == "tv") "tv" else "pc"
            }
            if (sendTargetedControlPayload(context, resolvedTarget) { t, devId, nowMs ->
                    QuickActionHelpers.buildMouseClickPayload(devId, nowMs, button, state, target = t)
                }
            ) {
                return true
            }
            return MainActivity.dispatchNativeControlAction(
                mapOf(
                    "kind" to "mouse_click",
                    "button" to button,
                    "state" to state,
                    "target" to resolvedTarget
                )
            )
        }

        fun sendMouseScroll(
            context: Context,
            dx: Float,
            dy: Float,
            target: String? = null
        ): Boolean {
            val resolvedTarget = (target ?: getActiveRemoteTarget(context)).let {
                if (it == "tv") "tv" else "pc"
            }
            if (sendTargetedControlPayload(context, resolvedTarget) { t, devId, nowMs ->
                    QuickActionHelpers.buildMouseScrollPayload(devId, nowMs, dx, dy, target = t)
                }
            ) {
                return true
            }
            return MainActivity.dispatchNativeControlAction(
                mapOf(
                    "kind" to "mouse_scroll",
                    "dx" to dx.toDouble(),
                    "dy" to dy.toDouble(),
                    "target" to resolvedTarget
                )
            )
        }

        fun sendMouseHide(
            context: Context,
            target: String? = null
        ): Boolean {
            val resolvedTarget = (target ?: getActiveRemoteTarget(context)).let {
                if (it == "tv") "tv" else "pc"
            }
            if (sendTargetedControlPayload(context, resolvedTarget) { t, devId, nowMs ->
                    QuickActionHelpers.buildMouseHidePayload(devId, nowMs, target = t)
                }
            ) {
                return true
            }
            return MainActivity.dispatchNativeControlAction(
                mapOf(
                    "kind" to "mouse_hide",
                    "target" to resolvedTarget
                )
            )
        }

        fun sendKeyAction(
            context: Context,
            key: String,
            longPress: Boolean = false,
            target: String? = null
        ): Boolean {
            val resolvedTarget = (target ?: getActiveRemoteTarget(context)).let {
                if (it == "tv") "tv" else "pc"
            }
            val svc = instance
            val peer = if (svc == null) {
                null
            } else if (resolvedTarget == "tv") {
                val directTv = svc.peers["tv"]
                if (directTv != null && directTv.connected && directTv.authenticated &&
                    directTv.socket != null && directTv.channel != null
                ) {
                    directTv
                } else {
                    svc.peers["pc"]
                }
            } else {
                svc.peers["pc"]
            }
            val ws = peer?.socket
            val ch = peer?.channel
            if (svc != null && peer != null && peer.connected && peer.authenticated &&
                ws != null && ch != null
            ) {
                val payload = QuickActionHelpers.buildKeyActionPayload(
                    deviceId = currentDeviceId(context),
                    timestampMs = System.currentTimeMillis(),
                    key = key,
                    longPress = longPress,
                    target = resolvedTarget
                )
                if (svc.sendEncrypted(ws, ch, payload)) return true
            }
            return MainActivity.dispatchNativeControlAction(
                mapOf(
                    "kind" to "key_action",
                    "key" to key,
                    "longPress" to longPress,
                    "target" to resolvedTarget
                )
            )
        }

        fun ensureConnected(context: Context) {
            try {
                val intent = Intent(context, EcosystemClipboardService::class.java)
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                    context.startForegroundService(intent)
                } else {
                    context.startService(intent)
                }
            } catch (_: Exception) {
            }
            instance?.reconnectIfDisconnected()
        }

        fun ensureConnectedNow() {
            instance?.reconnectIfNotAuthenticated()
        }

        fun getPeerConnectionStatus(): Map<String, Boolean> {
            val svc = instance
            val tvDirect = svc?.peers?.get("tv")?.let { it.connected && it.authenticated } == true
            val pc = svc?.peers?.get("pc")?.let { it.connected && it.authenticated } == true
            return mapOf(
                "tv" to (tvDirect || pc),
                "pc" to pc,
                "tvDirect" to tvDirect
            )
        }

        fun sendEncryptedMessage(targetRole: String, payloadJson: String): Boolean {
            val svc = instance ?: return false
            val resolvedRole = if (targetRole == "tv") "tv" else "pc"
            val peer = resolveDispatchPeer(svc, resolvedRole) ?: return false
            val ws = peer.socket ?: return false
            val ch = peer.channel ?: return false
            if (!peer.connected || !peer.authenticated) return false
            return svc.sendEncrypted(ws, ch, payloadJson)
        }

        fun sendRawJson(json: String): Boolean {
            return instance?.broadcastToAllPeers(json) ?: false
        }

        fun startAudioReceive(): Boolean {
            return instance?.startAudioStream(48000, 2) ?: false
        }

        fun stopAudioReceive() {
            instance?.stopAudioStream()
        }

        fun startCameraStream(
            facing: String = "back",
            width: Int = 1280,
            height: Int = 720,
            fps: Int = 30,
        ): Boolean {
            return instance?.startContinuityCamera(
                width.coerceIn(640, 1920),
                height.coerceIn(480, 1080),
                fps.coerceIn(10, 30),
                if (facing == "front") "front" else "back",
            ) ?: false
        }

        @Volatile private var pendingPreviewSurface: android.view.Surface? = null

        fun attachWebcamPreviewSurface(surface: android.view.Surface?) {
            pendingPreviewSurface = surface
            instance?.cameraStreamer?.attachPreviewSurface(surface)
        }

        fun getCameraStreamStatusMap(): Map<String, Any?> {
            val svc = instance ?: return mapOf(
                "active" to false,
                "facing" to "back",
                "width" to 1280,
                "height" to 720,
                "fps" to 30,
                "framesSent" to 0L,
                "status" to "idle",
                "lastError" to null,
            )
            val streamer = svc.cameraStreamer
            return mapOf(
                "active" to (streamer?.isRunning() == true),
                "facing" to (streamer?.getFacing() ?: svc.cameraFacing),
                "width" to (streamer?.getResolution()?.first ?: svc.cameraWidth),
                "height" to (streamer?.getResolution()?.second ?: svc.cameraHeight),
                "fps" to svc.cameraFps,
                "framesSent" to (streamer?.getSentFrames() ?: 0L),
                "status" to (streamer?.statusText ?: "idle"),
                "lastError" to streamer?.lastError,
            )
        }

        fun stopCameraStream() {
            instance?.stopContinuityCamera()
        }

        fun isAllFilesAccessGranted(): Boolean {
            return Build.VERSION.SDK_INT < Build.VERSION_CODES.R ||
                android.os.Environment.isExternalStorageManager()
        }

        private fun buildWebDavStatusMap(
            snap: WebDavStorageServer.StatusSnapshot,
        ): Map<String, Any?> = mapOf(
            "active" to snap.active,
            "protocol" to "webdav",
            "port" to snap.port,
            "roots" to snap.roots,
            "allFilesGranted" to isAllFilesAccessGranted(),
            "error" to snap.error,
        )

        fun startWebDavShare(context: Context, allowedPeerIp: String? = null): Map<String, Any?> {
            val svc = instance ?: return mapOf(
                "active" to false,
                "protocol" to "webdav",
                "port" to 0,
                "roots" to emptyList<String>(),
                "allFilesGranted" to isAllFilesAccessGranted(),
                "error" to "Background service is not running",
            )
            val pcIp = allowedPeerIp ?: svc.peers["pc"]?.currentUrl?.let {
                try { java.net.URI(it).host } catch (_: Exception) { null }
            }
            val snap = svc.webDavServer.start(bindPort = 0, allowedPeerIp = pcIp)
            svc.sendWebDavStatusToPc(snap)
            svc.refreshStatusNotification()
            return buildWebDavStatusMap(snap)
        }

        fun stopWebDavShare(context: Context): Map<String, Any?> {
            val svc = instance ?: return mapOf(
                "active" to false,
                "protocol" to "webdav",
                "port" to 0,
                "roots" to emptyList<String>(),
                "allFilesGranted" to isAllFilesAccessGranted(),
                "error" to null,
            )
            svc.webDavServer.stop()
            val snap = svc.webDavServer.statusSnapshot(includeToken = false)
            svc.sendWebDavStatusToPc(snap)
            svc.refreshStatusNotification()
            return buildWebDavStatusMap(snap)
        }

        fun getWebDavShareStatusMap(context: Context): Map<String, Any?> {
            val svc = instance ?: return mapOf(
                "active" to false,
                "protocol" to "webdav",
                "port" to 0,
                "roots" to emptyList<String>(),
                "allFilesGranted" to isAllFilesAccessGranted(),
                "error" to null,
            )
            return buildWebDavStatusMap(svc.webDavServer.statusSnapshot(includeToken = false))
        }

        fun switchCameraLens() {
            val svc = instance ?: return
            svc.cameraFacing = if (svc.cameraFacing == "front") "back" else "front"
            svc.cameraStreamer?.switchLens()
            svc.refreshStatusNotification()
        }

        fun startMicStream(): Boolean {
            return instance?.startContinuityMic(48000, 1) ?: false
        }

        fun getMicStreamStatusMap(): Map<String, Any?> {
            val streamer = instance?.micStreamer
            return mapOf(
                "active" to (streamer?.isRunning() == true),
                "status" to (streamer?.statusText ?: "idle"),
                "chunksSent" to (streamer?.getSentChunks() ?: 0L),
                "levelPct" to (streamer?.getLevelPct() ?: 0),
                "lastError" to streamer?.lastError,
            )
        }

        fun stopMicStream() {
            instance?.stopContinuityMic()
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

        fun getMyDeviceCertificateJson(context: Context, deviceId: String): String? {
            val sec = instance?.securityStore ?: DeviceSecurityStore(context)
            return sec.myCertificateJson(deviceId)?.toString()
        }

        fun applyTrustCircleSyncJson(context: Context, payloadJson: String): List<String>? {
            val obj = try {
                JSONObject(payloadJson)
            } catch (_: Exception) {
                return null
            }
            val sec = instance?.securityStore ?: DeviceSecurityStore(context)
            val res = sec.applyTrustCircleSync(obj)
            return res.getOrNull()
        }

        fun verifyServerCertificateJson(
            context: Context,
            serverDeviceId: String,
            serverPubkeyB64: String,
            certJson: String
        ): Boolean {
            val obj = try {
                JSONObject(certJson)
            } catch (_: Exception) {
                return false
            }
            val sec = instance?.securityStore ?: DeviceSecurityStore(context)
            return sec.verifyServerCertificate(serverDeviceId, serverPubkeyB64, obj)
        }

        fun isCircleRevoked(context: Context, deviceId: String): Boolean {
            val sec = instance?.securityStore ?: DeviceSecurityStore(context)
            return sec.trustCircle.isRevoked(deviceId)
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
            val keyRole = if (role == "tv") "tv" else "pc"
            val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            val prevWsUrl = prefs.getString("${keyRole}_ws_url", null)
            val prevDeviceId = prefs.getString(KEY_DEVICE_ID, null)
            val svc = instance
            val beforePub = svc?.securityStore?.publicKeyBase64()

            syncIdentity(context, deviceId, privateSeedB64)
            val afterPub = svc?.securityStore?.publicKeyBase64()
            prefs.edit()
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

            val peerState = svc?.peers?.get(keyRole)
            val alreadyAuthedSameTarget = prevWsUrl == wsUrl &&
                prevDeviceId == deviceId &&
                beforePub == afterPub &&
                peerState != null &&
                peerState.connected &&
                peerState.authenticated &&
                peerState.currentUrl == wsUrl
            if (!alreadyAuthedSameTarget) {
                svc?.reconnectRole(keyRole)
            }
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

        fun startFindDeviceAlarm(context: Context, message: String?) {
            FindDeviceAlarm.start(context, message)
        }

        fun stopFindDeviceAlarm(context: Context) {
            FindDeviceAlarm.stop(context)
        }

        fun capturePhotoToPc(mode: String = "photo", facing: String = "back"): Boolean {
            return instance?.triggerCameraCaptureToPc(mode, facing) ?: false
        }

        fun ringPcFromTile(context: Context): Boolean {
            val svc = instance
            if (svc != null) {
                val payload = QuickActionHelpers.buildFindPcPayload(
                    deviceId = currentDeviceId(context),
                    timestampMs = System.currentTimeMillis(),
                    message = "Find My PC from Quick Settings"
                )
                val pcPeer = svc.peers["pc"]
                val sentNative = if (pcPeer != null && pcPeer.connected && pcPeer.authenticated &&
                    pcPeer.socket != null && pcPeer.channel != null
                ) {
                    svc.sendEncrypted(pcPeer.socket!!, pcPeer.channel!!, payload)
                } else {
                    svc.broadcastToAllPeers(payload)
                }
                if (sentNative) return true
            }
            return MainActivity.dispatchNativeControlAction(
                mapOf(
                    "kind" to "find_pc",
                    "message" to "Find My PC from Quick Settings"
                )
            )
        }

        fun pushClipboardTextNow(context: Context, text: String): Boolean {
            if (text.isEmpty()) return false
            val svc = instance
            if (svc != null) {
                val hash = sha256Hex(text.toByteArray(Charsets.UTF_8))
                val payload = QuickActionHelpers.buildClipboardPayload(
                    deviceId = currentDeviceId(context),
                    timestampMs = System.currentTimeMillis(),
                    text = text,
                    sha256Hex = hash
                )
                lastObservedLocalClipHash = hash
                lastRemoteText = text
                lastRemoteHash = hash
                if (svc.broadcastClipboardToMesh(payload, excludeState = null, relayToLocalServer = true)) {
                    return true
                }
            }
            return MainActivity.dispatchNativeControlAction(
                mapOf(
                    "kind" to "send_clipboard",
                    "text" to text
                )
            )
        }

        fun getCurrentWifiSsid(context: Context): String? {
            return try {
                val wm = context.applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
                @Suppress("DEPRECATION")
                TrustedWifiPolicy.normalizeSsid(wm.connectionInfo?.ssid)
            } catch (_: Exception) {
                null
            }
        }

        fun isCurrentNetworkTrusted(context: Context): Boolean {
            val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            val enabled = prefs.getBoolean(KEY_TRUSTED_WIFI_ONLY, false)
            val csv = prefs.getString(KEY_TRUSTED_WIFI_SSIDS, "") ?: ""
            if (enabled && TrustedWifiPolicy.parseTrustedSsids(csv).isEmpty()) {
                return true
            }
            return TrustedWifiPolicy.isSsidAllowed(enabled, getCurrentWifiSsid(context), csv)
        }

        fun getAutomationSettings(context: Context): Map<String, Any> {
            val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            val enabled = prefs.getBoolean(KEY_TRUSTED_WIFI_ONLY, false)
            val csv = prefs.getString(KEY_TRUSTED_WIFI_SSIDS, "") ?: ""
            val currentSsid = getCurrentWifiSsid(context) ?: ""
            return mapOf(
                "trustedWifiOnly" to enabled,
                "trustedSsids" to TrustedWifiPolicy.parseTrustedSsids(csv),
                "currentSsid" to currentSsid,
                "networkAllowed" to TrustedWifiPolicy.isSsidAllowed(enabled, currentSsid, csv),
                "lastActiveTab" to prefs.getInt(KEY_LAST_ACTIVE_TAB, 0)
            )
        }

        fun setTrustedWifiOnly(context: Context, enabled: Boolean) {
            context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                .edit()
                .putBoolean(KEY_TRUSTED_WIFI_ONLY, enabled)
                .apply()
            instance?.onAutomationPolicyChanged()
        }

        fun addTrustedWifiSsid(context: Context, ssid: String) {
            val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            val next = TrustedWifiPolicy.addSsidToCsv(
                prefs.getString(KEY_TRUSTED_WIFI_SSIDS, ""),
                ssid
            )
            prefs.edit().putString(KEY_TRUSTED_WIFI_SSIDS, next).apply()
            instance?.onAutomationPolicyChanged()
        }

        fun removeTrustedWifiSsid(context: Context, ssid: String) {
            val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            val next = TrustedWifiPolicy.removeSsidFromCsv(
                prefs.getString(KEY_TRUSTED_WIFI_SSIDS, ""),
                ssid
            )
            prefs.edit().putString(KEY_TRUSTED_WIFI_SSIDS, next).apply()
            instance?.onAutomationPolicyChanged()
        }

        fun setLastActiveTab(context: Context, tab: Int) {
            context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                .edit()
                .putInt(KEY_LAST_ACTIVE_TAB, tab.coerceIn(0, 2))
                .apply()
        }

        fun getLastActiveTab(context: Context): Int {
            return context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                .getInt(KEY_LAST_ACTIVE_TAB, 0)
                .coerceIn(0, 2)
        }
    }

    private data class PeerSocketState(
        @Volatile var socket: WebSocket? = null,
        @Volatile var connected: Boolean = false,
        @Volatile var connecting: Boolean = false,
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
    private lateinit var fastInputClient: FastInputClient
    private val remoteInputExecutor = Executors.newSingleThreadExecutor { r ->
        Thread(r, "BgRemoteInput").apply { isDaemon = true }
    }
    private var fastClipPollerThread: Thread? = null
    private var audioPlayer: AudioStreamPlayer? = null
    private var cameraStreamer: ContinuityCameraStreamer? = null
    @Volatile private var cameraFacing: String = "back"
    @Volatile private var cameraWidth: Int = 1280
    @Volatile private var cameraHeight: Int = 720
    @Volatile private var cameraFps: Int = 30
    private var micStreamer: ContinuityMicStreamer? = null
    private val webDavServer = WebDavStorageServer()
    private var multicastLock: WifiManager.MulticastLock? = null
    private var wifiLock: WifiManager.WifiLock? = null
    private var wakeLock: PowerManager.WakeLock? = null
    private var networkCallback: ConnectivityManager.NetworkCallback? = null
    private var lastNetworkReconnectAtMs: Long = 0L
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

    private val telemetryRunnable = object : Runnable {
        override fun run() {
            sendTelemetrySnapshot()
            mainHandler.postDelayed(this, 30_000L)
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
        if (!isCurrentNetworkTrusted(this)) return@OnPrimaryClipChangedListener
        val clip = clipboardManager.primaryClip ?: return@OnPrimaryClipChangedListener
        if (clip.itemCount == 0) return@OnPrimaryClipChangedListener
        val item = clip.getItemAt(0)
        val uri = item.uri
        if (uri != null) {
            val mime = contentResolver.getType(uri) ?: ""
            if (mime.startsWith("image/")) {
                Thread { sendLocalClipboardImage(uri) }.start()
                return@OnPrimaryClipChangedListener
            }
        }
        val text = item.coerceToText(this)?.toString() ?: return@OnPrimaryClipChangedListener
        if (text.isEmpty() || text == lastRemoteText) return@OnPrimaryClipChangedListener
        val hash = sha256Hex(text.toByteArray(Charsets.UTF_8))
        if (hash == lastRemoteHash) return@OnPrimaryClipChangedListener

        lastObservedLocalClipHash = hash
        lastRemoteText = text
        lastRemoteHash = hash

        val payload = JSONObject()
            .put("type", "clipboard_sync")
            .put("device_id", currentDeviceId(this))
            .put("timestamp", System.currentTimeMillis())
            .put("mime_type", "text/plain")
            .put("payload", text)
            .put("content_hash", hash)
            .toString()

        broadcastClipboardToMesh(payload, excludeState = null, relayToLocalServer = true)
    }

    private fun sendLocalClipboardImage(uri: Uri) {
        try {
            val rawBytes = contentResolver.openInputStream(uri)?.use { it.readBytes() } ?: return
            val rawHash = sha256Hex(rawBytes)
            if (rawHash == lastRemoteHash) return

            val decoded = BitmapFactory.decodeByteArray(rawBytes, 0, rawBytes.size) ?: return
            val maxDim = 1600
            val scaled = if (decoded.width > maxDim || decoded.height > maxDim) {
                val scale = maxDim.toFloat() / maxOf(decoded.width, decoded.height)
                Bitmap.createScaledBitmap(
                    decoded,
                    (decoded.width * scale).toInt().coerceAtLeast(1),
                    (decoded.height * scale).toInt().coerceAtLeast(1),
                    true
                )
            } else {
                decoded
            }

            val pngOut = ByteArrayOutputStream()
            scaled.compress(Bitmap.CompressFormat.PNG, 95, pngOut)
            var encodedBytes = pngOut.toByteArray()
            var mime = "image/png"
            var b64 = CryptoPrimitives.encodeBase64(encodedBytes)
            if (b64.length > MAX_CLIPBOARD_IMAGE_B64) {
                val jpgOut = ByteArrayOutputStream()
                scaled.compress(Bitmap.CompressFormat.JPEG, 82, jpgOut)
                encodedBytes = jpgOut.toByteArray()
                mime = "image/jpeg"
                b64 = CryptoPrimitives.encodeBase64(encodedBytes)
            }
            if (b64.length > MAX_CLIPBOARD_IMAGE_B64) return
            val imgHash = sha256Hex(encodedBytes)
            if (imgHash == lastRemoteHash) return

            lastObservedLocalClipHash = imgHash
            lastRemoteHash = imgHash

            val payload = JSONObject()
                .put("type", "clipboard_sync")
                .put("device_id", currentDeviceId(this))
                .put("timestamp", System.currentTimeMillis())
                .put("mime_type", mime)
                .put("payload", b64)
                .put("content_hash", imgHash)
                .toString()
            broadcastClipboardToMesh(payload, excludeState = null, relayToLocalServer = true)
        } catch (_: Exception) {
        }
    }

    private fun isRunningOnTv(): Boolean {
        val uiMode = getSystemService(Context.UI_MODE_SERVICE) as UiModeManager
        return uiMode.currentModeType == Configuration.UI_MODE_TYPE_TELEVISION ||
            packageManager.hasSystemFeature(PackageManager.FEATURE_LEANBACK)
    }

    override fun onCreate() {
        super.onCreate()
        instance = this
        activeRemoteTarget = getActiveRemoteTarget(this)
        securityStore = DeviceSecurityStore(this)
        ensureNotificationChannel()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            val fgsTypes = ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE
            startForeground(NOTIFICATION_ID, buildNotification("Encrypted mesh ready"), fgsTypes)
        } else {
            startForeground(NOTIFICATION_ID, buildNotification("Encrypted mesh ready"))
        }
        clipboardManager = getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        clipboardManager.addPrimaryClipChangedListener(clipListener)
        FastInputClient.ensureTokenFiles(this, securityStore)
        fastInputClient = FastInputClient(this)

        if (isRunningOnTv()) {
            val tvId = currentDeviceId(this)
            localServer = LocalPeerServer(this, tvId, securityStore, "tv").also { it.start() }
            updateNotification("TV Peer Server active (Encrypted :8900)")
        }

        connectRole("pc")
        if (!isRunningOnTv()) {
            connectRole("tv")
        }
        registerNetworkConnectivityCallback()
        startBackgroundClipboardPoller()
        acquireNetworkLocks()
        mainHandler.postDelayed(wakeRenewRunnable, 8 * 60 * 1000L)
        mainHandler.postDelayed(telemetryRunnable, 5_000L)
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val isBootStart = (intent?.getBooleanExtra(EXTRA_BOOT_START, false) == true) || bootLaunchInProgress
        bootLaunchInProgress = false
        if (!isBootStart && Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            val hasMic = ContextCompat.checkSelfPermission(
                this,
                Manifest.permission.RECORD_AUDIO
            ) == PackageManager.PERMISSION_GRANTED
            if (hasMic) {
                try {
                    startForeground(
                        NOTIFICATION_ID,
                        buildNotification("Encrypted mesh ready"),
                        ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE or
                            ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE
                    )
                } catch (_: Exception) {
                }
            }
        }
        if (intent?.action == FindDeviceAlarm.ACTION_STOP_RING) {
            FindDeviceAlarm.stop(this)
            return START_STICKY
        }
        if (intent?.action == EcosystemAccessibilityService.ACTION_STOP_UC_SESSION) {
            EcosystemAccessibilityService.instance?.hideCursor()
            return START_STICKY
        }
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
        unregisterNetworkConnectivityCallback()
        mainHandler.removeCallbacks(wakeRenewRunnable)
        mainHandler.removeCallbacks(telemetryRunnable)
        FindDeviceAlarm.stop(this)
        EcosystemAccessibilityService.instance?.hideCursor()
        releaseNetworkLocks()
        stopAudioStream()
        stopContinuityCamera()
        stopContinuityMic()
        webDavServer.stop()
        localServer?.stop()
        localServer = null
        fastClipPollerThread?.interrupt()
        fastClipPollerThread = null
        if (::fastInputClient.isInitialized) {
            fastInputClient.close()
        }
        remoteInputExecutor.shutdownNow()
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

    private fun registerNetworkConnectivityCallback() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.N) return
        try {
            val cm = getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager ?: return
            val cb = object : ConnectivityManager.NetworkCallback() {
                override fun onAvailable(network: Network) {
                    val now = System.currentTimeMillis()
                    if (now - lastNetworkReconnectAtMs < 2_000L) return
                    lastNetworkReconnectAtMs = now
                    mainHandler.postDelayed({
                        acquireNetworkLocks()
                        reconnectIfDisconnected()
                        if (isRunningOnTv()) {
                            localServer?.reregisterMdns()
                        }
                    }, 600L)
                }
            }
            networkCallback = cb
            cm.registerDefaultNetworkCallback(cb)
        } catch (_: Exception) {
        }
    }

    private fun unregisterNetworkConnectivityCallback() {
        val cb = networkCallback ?: return
        networkCallback = null
        try {
            val cm = getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager ?: return
            cm.unregisterNetworkCallback(cb)
        } catch (_: Exception) {
        }
    }

    fun reconnectIfDisconnected() {
        val pcState = peers["pc"]
        if (pcState == null || !pcState.connected) {
            connectRole("pc")
        }
        if (!isRunningOnTv()) {
            val tvState = peers["tv"]
            if (tvState == null || !tvState.connected) {
                connectRole("tv")
            }
        }
    }

    fun reconnectIfNotAuthenticated() {
        mainHandler.post {
            val roles = if (isRunningOnTv()) listOf("pc") else listOf("pc", "tv")
            for (role in roles) {
                val st = peers[role]
                if (st == null || (!st.connected && !st.connecting)) {
                    st?.retryDelayMs = 2000L
                    connectRole(role)
                } else if (!st.authenticated && !st.connecting) {
                    reconnectRole(role)
                }
            }
        }
    }

    fun reconnectRole(role: String) {
        val state = peers.computeIfAbsent(role) { PeerSocketState() }
        state.retryRunnable?.let { mainHandler.removeCallbacks(it) }
        state.socket?.cancel()
        state.socket = null
        state.connected = false
        state.connecting = false
        state.authenticated = false
        state.channel = null
        state.retryDelayMs = 2000L
        connectRole(role)
    }

    private fun connectRole(role: String) {
        if (!isCurrentNetworkTrusted(this)) {
            Log.w("EcosystemBg", "connectRole($role) skipped: untrusted Wi-Fi ssid=${getCurrentWifiSsid(this)}")
            refreshStatusNotification()
            return
        }
        val prefs = getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
        val wsUrl = prefs.getString("${role}_ws_url", null)
            ?: if (role == "pc") prefs.getString("ws_url", null) else null
        val peerName = prefs.getString("${role}_name", null)
            ?: if (role == "tv") "Android TV" else "PC Hub"

        if (wsUrl.isNullOrBlank()) {
            Log.d("EcosystemBg", "connectRole($role) skipped: blank wsUrl")
            return
        }

        val state = peers.computeIfAbsent(role) { PeerSocketState() }
        if ((state.connected || state.connecting) && state.currentUrl == wsUrl) return

        state.currentUrl = wsUrl
        state.peerName = peerName
        state.connected = false
        state.connecting = true
        state.authenticated = false
        state.channel = null
        state.socket?.cancel()

        Log.i("EcosystemBg", "connectRole($role) dialing $wsUrl")
        val request = Request.Builder().url(wsUrl).build()
        state.socket = httpClient.newWebSocket(request, object : WebSocketListener() {
            override fun onOpen(webSocket: WebSocket, response: Response) {
                state.connected = true
                state.connecting = false
                state.authenticated = false
                state.channel = null
                state.retryDelayMs = 2000L
                Log.i("EcosystemBg", "WS open role=$role url=$wsUrl")
                refreshStatusNotification()
            }

            override fun onMessage(webSocket: WebSocket, text: String) {
                handleInboundMessage(role, webSocket, state, text)
            }

            override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                state.connected = false
                state.connecting = false
                state.authenticated = false
                state.channel = null
                if (role == "pc") {
                    webDavServer.stop()
                    stopContinuityCamera()
                }
                Log.w("EcosystemBg", "WS failure role=$role: ${t.message}")
                EcosystemAccessibilityService.instance?.hideCursor()
                EcosystemMediaSessionService.onTargetDisconnected(this@EcosystemClipboardService, role)
                refreshStatusNotification()
                requestQuickTilesRefresh(this@EcosystemClipboardService)
                EcosystemWidgetProvider.refreshAllWidgets(this@EcosystemClipboardService)
                scheduleReconnect(role, state)
            }

            override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                state.connected = false
                state.connecting = false
                state.authenticated = false
                state.channel = null
                if (role == "pc") {
                    webDavServer.stop()
                    stopContinuityCamera()
                }
                Log.i("EcosystemBg", "WS closed role=$role code=$code reason=$reason")
                EcosystemAccessibilityService.instance?.hideCursor()
                EcosystemMediaSessionService.onTargetDisconnected(this@EcosystemClipboardService, role)
                refreshStatusNotification()
                requestQuickTilesRefresh(this@EcosystemClipboardService)
                EcosystemWidgetProvider.refreshAllWidgets(this@EcosystemClipboardService)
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

    private fun onAutomationPolicyChanged() {
        if (!isCurrentNetworkTrusted(this)) {
            for (state in peers.values) {
                state.retryRunnable?.let { mainHandler.removeCallbacks(it) }
                state.socket?.close(1000, "Untrusted Wi-Fi")
                state.socket = null
                state.connected = false
                state.connecting = false
                state.authenticated = false
                state.channel = null
            }
            refreshStatusNotification()
        } else {
            reconnectRole("pc")
            reconnectRole("tv")
        }
    }

    private fun refreshStatusNotification() {
        val activeNames = peers.values.filter { it.authenticated }.map { it.peerName }
        val text = when {
            !isCurrentNetworkTrusted(this) -> {
                val ssid = getCurrentWifiSsid(this) ?: "untrusted"
                "Paused on untrusted Wi-Fi ($ssid)"
            }
            cameraStreamer?.isRunning() == true && micStreamer?.isRunning() == true -> {
                "PC Webcam + Pixel Mic live"
            }
            cameraStreamer?.isRunning() == true -> {
                val res = if (cameraHeight >= 1080) "1080p" else "720p"
                val lens = if (cameraFacing == "front") "Front" else "Back"
                "PC Webcam live (${res}${cameraFps} · $lens)"
            }
            micStreamer?.isRunning() == true -> "Pixel Mic live (48 kHz mono)"
            webDavServer.isRunning() -> "Files shared for Dolphin (WebDAV :${webDavServer.getPort()})"
            activeNames.isNotEmpty() -> "Encrypted link: ${activeNames.joinToString(" • ")}"
            isRunningOnTv() && securityStore.policy.isPairingOpen() ->
                "TV Pairing Open (PIN: ${securityStore.policy.currentPinOrNull() ?: ""})"
            isRunningOnTv() -> "TV Peer Server active (Encrypted :8900)"
            else -> "Searching for paired devices..."
        }
        updateNotification(text)
    }

    private fun sendEncrypted(ws: WebSocket, ch: SecureChannelKt, plaintextJson: String): Boolean {
        synchronized(ch) {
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

    private fun broadcastClipboardToMesh(
        json: String,
        excludeState: PeerSocketState? = null,
        relayToLocalServer: Boolean = true
    ): Boolean {
        var sentAny = false
        for (peerState in peers.values) {
            if (peerState === excludeState) continue
            val ws = peerState.socket
            val ch = peerState.channel
            if (peerState.connected && peerState.authenticated && ws != null && ch != null) {
                if (sendEncrypted(ws, ch, json)) {
                    sentAny = true
                }
            }
        }
        if (relayToLocalServer && localServer?.broadcastClipboard(json) == true) {
            sentAny = true
        }
        return sentAny
    }

    private fun startBackgroundClipboardPoller() {
        fastClipPollerThread?.interrupt()
        lateinit var poller: Thread
        poller = Thread {
            while (fastClipPollerThread === poller && !Thread.currentThread().isInterrupted) {
                try {
                    Thread.sleep(850L)
                } catch (_: InterruptedException) {
                    break
                }
                if (fastClipPollerThread !== poller) break
                if (!isCurrentNetworkTrusted(this)) continue
                val hasPeer = peers.values.any {
                    it.connected && it.authenticated && it.socket != null && it.channel != null
                } || (localServer?.hasClipboardClients() == true)
                if (!hasPeer) continue

                val text = if (::fastInputClient.isInitialized) {
                    fastInputClient.getClipboardText()
                } else {
                    null
                } ?: continue

                val hash = sha256Hex(text.toByteArray(Charsets.UTF_8))
                val prevObserved = lastObservedLocalClipHash
                if (prevObserved == null) {
                    lastObservedLocalClipHash = hash
                    continue
                }
                if (hash != prevObserved && hash != lastRemoteHash && text != lastRemoteText) {
                    lastObservedLocalClipHash = hash
                    lastRemoteText = text
                    lastRemoteHash = hash
                    val payload = QuickActionHelpers.buildClipboardPayload(
                        deviceId = currentDeviceId(this),
                        timestampMs = System.currentTimeMillis(),
                        text = text,
                        sha256Hex = hash
                    )
                    if (broadcastClipboardToMesh(payload, excludeState = null, relayToLocalServer = true)) {
                        Log.i("EcosystemBg", "Background clipboard synced (${text.length} chars)")
                    }
                }
            }
        }
        poller.isDaemon = true
        poller.name = "EcosystemBgClipboardPoller"
        fastClipPollerThread = poller
        poller.start()
    }

    private fun isMessageTargetedAtThisDevice(target: String?, allowBlank: Boolean): Boolean {
        val clean = target?.trim()?.lowercase()?.takeIf { it.isNotEmpty() }
        val myRole = if (isRunningOnTv()) "tv" else "phone"
        return clean == myRole || (allowBlank && clean == null)
    }

    private fun getRealScreenSize(): Pair<Int, Int> {
        val wm = getSystemService(Context.WINDOW_SERVICE) as? WindowManager
        if (wm != null && Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val b = wm.maximumWindowMetrics.bounds
            if (b.width() > 0 && b.height() > 0) {
                return b.width() to b.height()
            }
        }
        val dm = DisplayMetrics()
        @Suppress("DEPRECATION")
        wm?.defaultDisplay?.getRealMetrics(dm)
        if (dm.widthPixels > 0 && dm.heightPixels > 0) {
            return dm.widthPixels to dm.heightPixels
        }
        val resDm = resources.displayMetrics
        return resDm.widthPixels.coerceAtLeast(1080) to resDm.heightPixels.coerceAtLeast(1920)
    }

    private fun dispatchAudioMediaFallback(key: String): Boolean {
        val audio = getSystemService(Context.AUDIO_SERVICE) as? AudioManager ?: return false
        when (key) {
            "VolumeUp" -> {
                audio.adjustStreamVolume(AudioManager.STREAM_MUSIC, AudioManager.ADJUST_RAISE, AudioManager.FLAG_SHOW_UI)
                return true
            }
            "VolumeDown" -> {
                audio.adjustStreamVolume(AudioManager.STREAM_MUSIC, AudioManager.ADJUST_LOWER, AudioManager.FLAG_SHOW_UI)
                return true
            }
            "VolumeMute", "Mute" -> {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                    audio.adjustStreamVolume(AudioManager.STREAM_MUSIC, AudioManager.ADJUST_TOGGLE_MUTE, AudioManager.FLAG_SHOW_UI)
                    return true
                }
                return false
            }
            "MediaPlayPause" -> {
                if (!EcosystemNotificationListener.dispatchMediaTransportAction(this, "play_pause")) {
                    audio.dispatchMediaKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE))
                    audio.dispatchMediaKeyEvent(KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE))
                }
                return true
            }
            "MediaPlay" -> {
                if (!EcosystemNotificationListener.dispatchMediaTransportAction(this, "play")) {
                    audio.dispatchMediaKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_MEDIA_PLAY))
                    audio.dispatchMediaKeyEvent(KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_MEDIA_PLAY))
                }
                return true
            }
            "MediaPause" -> {
                if (!EcosystemNotificationListener.dispatchMediaTransportAction(this, "pause")) {
                    audio.dispatchMediaKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_MEDIA_PAUSE))
                    audio.dispatchMediaKeyEvent(KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_MEDIA_PAUSE))
                }
                return true
            }
            "MediaStop" -> {
                if (!EcosystemNotificationListener.dispatchMediaTransportAction(this, "stop")) {
                    audio.dispatchMediaKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_MEDIA_STOP))
                    audio.dispatchMediaKeyEvent(KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_MEDIA_STOP))
                }
                return true
            }
            "MediaNext" -> {
                if (!EcosystemNotificationListener.dispatchMediaTransportAction(this, "next")) {
                    audio.dispatchMediaKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_MEDIA_NEXT))
                    audio.dispatchMediaKeyEvent(KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_MEDIA_NEXT))
                }
                return true
            }
            "MediaPrev", "MediaPrevious" -> {
                if (!EcosystemNotificationListener.dispatchMediaTransportAction(this, "previous")) {
                    audio.dispatchMediaKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_MEDIA_PREVIOUS))
                    audio.dispatchMediaKeyEvent(KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_MEDIA_PREVIOUS))
                }
                return true
            }
            "MediaRewind" -> {
                if (!EcosystemNotificationListener.dispatchMediaTransportAction(this, "rewind")) {
                    audio.dispatchMediaKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_MEDIA_REWIND))
                    audio.dispatchMediaKeyEvent(KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_MEDIA_REWIND))
                }
                return true
            }
            "MediaFastForward" -> {
                if (!EcosystemNotificationListener.dispatchMediaTransportAction(this, "fast_forward")) {
                    audio.dispatchMediaKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_MEDIA_FAST_FORWARD))
                    audio.dispatchMediaKeyEvent(KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_MEDIA_FAST_FORWARD))
                }
                return true
            }
            else -> return false
        }
    }

    private fun dispatchRemoteKeyOnDevice(key: String, longPress: Boolean = false) {
        if (key.isBlank()) return
        if (key == "Notifications") {
            fastInputClient.expandNotifications()
            return
        }
        val code = QuickActionHelpers.mapKeyNameToAndroidKeyCode(key)
        if (code != null && fastInputClient.sendKey(code, longPress)) {
            return
        }
        if (dispatchAudioMediaFallback(key)) {
            return
        }
        if (isUniversalControlOptIn(this)) {
            EcosystemAccessibilityService.instance?.performKey(key)
        }
    }

    private fun handleInboundMessage(role: String, ws: WebSocket, state: PeerSocketState, raw: String) {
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

                // Mutual authentication: check CRL revocation, then pinned key OR valid root-signed Trust Circle cert!
                if (securityStore.trustCircle.isRevoked(serverId)) {
                    ws.close(4003, "Revoked server identity")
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
                    Log.w("EcosystemBg", "Closing unpinned server identity id=$serverId")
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

                val myCaps = listOf(
                    "accessibility_input",
                    "audio_stream",
                    "camera_capture",
                    "camera_stream",
                    "cast",
                    "clipboard",
                    "clipboard_image",
                    "display_stream",
                    "encrypted_cast",
                    "files.v2",
                    "find_device",
                    "h264_stream",
                    "handoff",
                    "input",
                    "media_control",
                    "mic_stream",
                    "notifications",
                    "quick_actions",
                    "storage_browser",
                    "telemetry",
                    "theme_sync",
                    "trust_circle",
                    "tv_voice_search",
                    "universal_control"
                )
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
                    .put("app_version", "1.8.1")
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
                val myDevId = currentDeviceId(this)
                val sig = securityStore.signBytes(ch.channelBinding)
                val authRespObj = JSONObject()
                    .put("type", "auth_response")
                    .put("device_id", myDevId)
                    .put("timestamp", System.currentTimeMillis())
                    .put("signature", sig)
                securityStore.myCertificateJson(myDevId)?.let {
                    authRespObj.put("device_cert", it)
                }
                sendEncrypted(ws, ch, authRespObj.toString())
                return
            }

            if (outerType != "encrypted_frame") return
            val ch = state.channel ?: return
            val decrypted = ch.decryptText(outer.optLong("counter", -1L), outer.optString("ciphertext", ""))
            val obj = JSONObject(decrypted)

            when (obj.optString("type")) {
                "auth_result" -> {
                    state.authenticated = obj.optBoolean("authenticated", false)
                    Log.i("EcosystemBg", "auth_result peer=${state.peerName} ok=${state.authenticated}")
                    if (!state.authenticated) {
                        val reason = obj.optString("reason", "unknown")
                        Log.w("EcosystemBg", "Auth rejected peer=${state.peerName} role=$role reason=$reason")
                        state.connected = false
                        state.connecting = false
                        state.channel = null
                        state.retryDelayMs = state.retryDelayMs.coerceAtLeast(5_000L)
                        try { ws.close(1008, "auth_rejected") } catch (_: Exception) {}
                        refreshStatusNotification()
                        requestQuickTilesRefresh(this)
                        EcosystemWidgetProvider.refreshAllWidgets(this)
                        scheduleReconnect(role, state)
                        return
                    }
                    refreshStatusNotification()
                    requestQuickTilesRefresh(this)
                    EcosystemWidgetProvider.refreshAllWidgets(this)
                    sendTelemetrySnapshot()
                    if (!isRunningOnTv()) {
                        EcosystemNotificationListener.refreshPhoneMediaSnapshot()
                    }
                }

                "clipboard_sync" -> {
                    if (!state.authenticated) return
                    val mime = obj.optString("mime_type", "text/plain")
                    val payload = obj.optString("payload", "")
                    val contentHash = obj.optString("content_hash", "")
                    if (payload.isEmpty()) return

                    if (mime.startsWith("image/")) {
                        val raw = CryptoPrimitives.decodeBase64(payload) ?: return
                        val computedHash = if (contentHash.isNotEmpty()) contentHash else sha256Hex(raw)
                        if (computedHash == lastRemoteHash) return
                        lastRemoteHash = computedHash
                        lastObservedLocalClipHash = computedHash
                        try {
                            val dir = File(cacheDir, "clipboard_images").apply { mkdirs() }
                            val ext = if (mime.contains("jpeg") || mime.contains("jpg")) "jpg" else "png"
                            val outFile = File(dir, "clip_${System.currentTimeMillis()}.$ext")
                            FileOutputStream(outFile).use { it.write(raw) }
                            val uri = FileProvider.getUriForFile(
                                this,
                                "$packageName.fileprovider",
                                outFile
                            )
                            mainHandler.post {
                                try {
                                    clipboardManager.setPrimaryClip(
                                        ClipData.newUri(contentResolver, "EcosystemImage", uri)
                                    )
                                } catch (_: Exception) {
                                }
                            }
                        } catch (_: Exception) {
                        }
                        val relayJson = QuickActionHelpers.buildClipboardPayload(
                            deviceId = currentDeviceId(this),
                            timestampMs = obj.optLong("timestamp", System.currentTimeMillis()),
                            text = payload,
                            sha256Hex = computedHash,
                            mimeType = mime
                        )
                        broadcastClipboardToMesh(relayJson, excludeState = state, relayToLocalServer = true)
                    } else {
                        val computedHash = if (contentHash.isNotEmpty()) {
                            contentHash
                        } else {
                            sha256Hex(payload.toByteArray(Charsets.UTF_8))
                        }
                        if (computedHash != lastRemoteHash) {
                            lastRemoteText = payload
                            lastRemoteHash = computedHash
                            lastObservedLocalClipHash = computedHash
                            mainHandler.post {
                                try {
                                    clipboardManager.setPrimaryClip(
                                        ClipData.newPlainText("EcosystemSync", payload)
                                    )
                                } catch (_: Exception) {
                                    Thread {
                                        if (::fastInputClient.isInitialized) {
                                            fastInputClient.setClipboardText(payload)
                                        }
                                    }.start()
                                }
                            }
                            val relayJson = QuickActionHelpers.buildClipboardPayload(
                                deviceId = currentDeviceId(this),
                                timestampMs = obj.optLong("timestamp", System.currentTimeMillis()),
                                text = payload,
                                sha256Hex = computedHash,
                                mimeType = mime
                            )
                            broadcastClipboardToMesh(relayJson, excludeState = state, relayToLocalServer = true)
                        }
                    }
                }

                "notification_action" -> {
                    if (!state.authenticated) return
                    val notifId = obj.optString("notification_id", "")
                    val action = obj.optString("action", "")
                    if (notifId.isEmpty()) return
                    when (action) {
                        "dismiss" -> EcosystemNotificationListener.dismissNotification(notifId)
                        "reply" -> {
                            val replyText = obj.optString("reply_text", "")
                            if (replyText.isNotBlank()) {
                                EcosystemNotificationListener.performRemoteReply(
                                    this,
                                    notifId,
                                    replyText
                                )
                            }
                        }
                    }
                }

                "handoff_activity" -> {
                    if (!state.authenticated) return
                    val target = obj.optString("target", "").trim().lowercase()
                    val myRole = if (isRunningOnTv()) "tv" else "phone"
                    if (target.isNotEmpty() && target != myRole) return
                    val url = obj.optString("url", "").trim()
                    val title = obj.optString("title", "").trim()
                    val autoOpen = obj.optBoolean("auto_open", false)
                    val posMs = if (obj.has("position_ms") && !obj.isNull("position_ms")) {
                        obj.optLong("position_ms", 0L).takeIf { it >= 0L }
                    } else {
                        null
                    }
                    if (HandoffUrlHelper.isSafeWebUrl(url)) {
                        val finalUrl = HandoffUrlHelper.applyTimestamp(url, posMs)
                        if (isRunningOnTv() && autoOpen) {
                            mainHandler.post {
                                try {
                                    val viewIntent = Intent(Intent.ACTION_VIEW, Uri.parse(finalUrl)).apply {
                                        flags = Intent.FLAG_ACTIVITY_NEW_TASK
                                    }
                                    startActivity(viewIntent)
                                    if (posMs != null && posMs >= 1000L) {
                                        mainHandler.postDelayed({
                                            try {
                                                val snap = EcosystemNotificationListener.queryActiveMediaSnapshotJson(this, "tv")
                                                val curPos = snap?.first?.optLong("position_ms", 0L) ?: 0L
                                                if (curPos < 3000L) {
                                                    EcosystemNotificationListener.dispatchMediaTransportAction(this, "seek", posMs)
                                                }
                                            } catch (_: Exception) {
                                            }
                                        }, 2800L)
                                    }
                                } catch (_: Exception) {
                                }
                            }
                        } else {
                            postHandoffNotification(title, finalUrl, posMs)
                        }
                    }
                }

                "audio_stream_control" -> {
                    if (!state.authenticated) return
                    val action = obj.optString("action", "")
                    val target = obj.optString("target", "")
                    val myRole = if (isRunningOnTv()) "tv" else "phone"
                    if (action == "start") {
                        if (target.isEmpty() || target == myRole) {
                            val sr = obj.optInt("sample_rate", 48000)
                            val chs = obj.optInt("channels", 2)
                            startAudioStream(sr, chs)
                        }
                    } else if (action == "stop") {
                        stopAudioStream()
                    }
                }

                "camera_stream_control" -> {
                    if (!state.authenticated || isRunningOnTv()) return
                    when (obj.optString("action", "")) {
                        "start" -> {
                            val w = obj.optInt("width", 1280)
                            val h = obj.optInt("height", 720)
                            val fps = obj.optInt("fps", 30)
                            val face = obj.optString("facing", "back")
                            startContinuityCamera(w, h, fps, face)
                        }
                        "switch_lens" -> {
                            cameraFacing = if (cameraFacing == "front") "back" else "front"
                            cameraStreamer?.switchLens()
                            refreshStatusNotification()
                        }
                        "stop" -> stopContinuityCamera()
                    }
                }

                "mic_stream_control" -> {
                    if (!state.authenticated || isRunningOnTv()) return
                    when (obj.optString("action", "")) {
                        "start" -> {
                            val sr = obj.optInt("sample_rate", 48000)
                            val chs = obj.optInt("channels", 1)
                            startContinuityMic(sr, chs)
                        }
                        "stop" -> stopContinuityMic()
                    }
                }

                "find_device" -> {
                    if (!state.authenticated) return
                    val action = obj.optString("action", "")
                    val target = obj.optString("target", "")
                    val myRole = if (isRunningOnTv()) "tv" else "phone"
                    if (target.isEmpty() || target == myRole) {
                        if (action == "ring") {
                            FindDeviceAlarm.start(this, obj.optString("message", "Find My Device from PC"))
                        } else if (action == "stop") {
                            FindDeviceAlarm.stop(this)
                        }
                    }
                }

                "camera_capture" -> {
                    if (!state.authenticated || isRunningOnTv()) return
                    if (obj.optString("action", "") == "request") {
                        val mode = obj.optString("mode", "photo")
                        val facing = obj.optString("facing", "back")
                        triggerCameraCaptureToPc(mode, facing)
                    }
                }

                "media_state" -> {
                    if (!state.authenticated) return
                    if (isRunningOnTv()) {
                        mainHandler.post {
                            MainActivity.platformChannel?.invokeMethod("onLocalPeerMessage", decrypted)
                        }
                        return
                    }
                    val fallbackTarget = if (state === peers["tv"]) "tv" else "pc"
                    val target = obj.optString("target", fallbackTarget).ifBlank { fallbackTarget }
                    if (target == "phone") return
                    val player = obj.optString("player", "")
                    val status = obj.optString("status", "stopped")
                    val title = obj.optString("title", "")
                    val artist = obj.optString("artist", "")
                    val volume = if (obj.has("volume") && !obj.isNull("volume")) obj.optDouble("volume", Double.NaN) else Double.NaN
                    val muted = obj.optBoolean("muted", false)
                    val positionMs = if (obj.has("position_ms") && !obj.isNull("position_ms")) obj.optLong("position_ms", 0L) else 0L
                    EcosystemMediaSessionService.updateFromMediaState(
                        context = this,
                        target = target,
                        player = player,
                        status = status,
                        title = title,
                        artist = artist,
                        volume = if (volume.isNaN()) null else volume,
                        muted = muted,
                        positionMs = positionMs
                    )
                }

                "universal_control_state" -> {
                    if (!state.authenticated) return
                    if (!isUniversalControlOptIn(this)) {
                        EcosystemAccessibilityService.disableActiveService()
                        return
                    }
                    val active = obj.optBoolean("active", false)
                    val target = obj.optString("target", "phone")
                    val myRole = if (isRunningOnTv()) "tv" else "phone"
                    if (target.isEmpty() || target == myRole || !active) {
                        val cx = obj.optDouble("cursor_x", 0.5).toFloat()
                        val cy = obj.optDouble("cursor_y", 0.5).toFloat()
                        EcosystemAccessibilityService.instance?.updateCursor(active, cx, cy)
                    }
                }

                "remote_pointer" -> {
                    if (!state.authenticated) return
                    val target = obj.optString("target", "").ifBlank { null }
                    if (!isMessageTargetedAtThisDevice(target, allowBlank = false)) return
                    val act = obj.optString("action", "")
                    val nx = obj.optDouble("x", 0.5).toFloat().coerceIn(0f, 1f)
                    val ny = obj.optDouble("y", 0.5).toFloat().coerceIn(0f, 1f)
                    val nx2 = obj.optDouble("x2", 0.5).toFloat().coerceIn(0f, 1f)
                    val ny2 = obj.optDouble("y2", 0.5).toFloat().coerceIn(0f, 1f)
                    val durMs = obj.optLong("duration_ms", 220L).coerceIn(10L, 5000L)
                    val key = obj.optString("key", "")
                    val txt = obj.optString("text", "")
                    remoteInputExecutor.execute {
                        when (act) {
                            "tap" -> {
                                val (w, h) = getRealScreenSize()
                                val px = (nx * w).toInt().coerceIn(0, (w - 1).coerceAtLeast(0))
                                val py = (ny * h).toInt().coerceIn(0, (h - 1).coerceAtLeast(0))
                                if (!fastInputClient.sendTap(px, py) && isUniversalControlOptIn(this)) {
                                    EcosystemAccessibilityService.instance?.performTap(nx, ny)
                                }
                            }
                            "swipe" -> {
                                val (w, h) = getRealScreenSize()
                                val px1 = (nx * w).toInt().coerceIn(0, (w - 1).coerceAtLeast(0))
                                val py1 = (ny * h).toInt().coerceIn(0, (h - 1).coerceAtLeast(0))
                                val px2 = (nx2 * w).toInt().coerceIn(0, (w - 1).coerceAtLeast(0))
                                val py2 = (ny2 * h).toInt().coerceIn(0, (h - 1).coerceAtLeast(0))
                                if (!fastInputClient.sendSwipe(px1, py1, px2, py2, durMs.toInt()) &&
                                    isUniversalControlOptIn(this)
                                ) {
                                    EcosystemAccessibilityService.instance?.performSwipe(nx, ny, nx2, ny2, durMs)
                                }
                            }
                            "key" -> dispatchRemoteKeyOnDevice(key, longPress = false)
                            "text" -> {
                                if (txt.isNotEmpty() &&
                                    !fastInputClient.injectText(txt) &&
                                    isUniversalControlOptIn(this)
                                ) {
                                    EcosystemAccessibilityService.instance?.inputText(txt)
                                }
                            }
                            "mouse_hide" -> fastInputClient.hideMouse()
                        }
                    }
                }

                "key_action" -> {
                    if (!state.authenticated) return
                    val target = obj.optString("target", "").ifBlank { null }
                    if (!isMessageTargetedAtThisDevice(target, allowBlank = isRunningOnTv())) return
                    val key = obj.optString("key", "")
                    val longPress = obj.optBoolean("long_press", false)
                    if (key.isNotEmpty()) {
                        remoteInputExecutor.execute { dispatchRemoteKeyOnDevice(key, longPress) }
                    }
                }

                "mouse_move" -> {
                    if (!state.authenticated) return
                    val target = obj.optString("target", "").ifBlank { null }
                    if (!isMessageTargetedAtThisDevice(target, allowBlank = false)) return
                    val dx = obj.optDouble("dx", 0.0)
                    val dy = obj.optDouble("dy", 0.0)
                    remoteInputExecutor.execute { fastInputClient.sendMouseMove(dx, dy) }
                }

                "mouse_click" -> {
                    if (!state.authenticated) return
                    val target = obj.optString("target", "").ifBlank { null }
                    if (!isMessageTargetedAtThisDevice(target, allowBlank = false)) return
                    val button = obj.optString("button", "left")
                    val btnState = obj.optString("state", "click")
                    remoteInputExecutor.execute { fastInputClient.sendMouseClick(button, btnState) }
                }

                "mouse_scroll" -> {
                    if (!state.authenticated) return
                    val target = obj.optString("target", "").ifBlank { null }
                    if (!isMessageTargetedAtThisDevice(target, allowBlank = false)) return
                    val dx = obj.optDouble("dx", 0.0)
                    val dy = obj.optDouble("dy", 0.0)
                    remoteInputExecutor.execute { fastInputClient.sendMouseScroll(dx, dy) }
                }

                "media_control" -> {
                    if (!state.authenticated || isRunningOnTv()) return
                    val target = obj.optString("target", "phone").ifBlank { "phone" }
                    if (!isMessageTargetedAtThisDevice(target, allowBlank = true)) return
                    val action = obj.optString("action", "")
                    val posMs = if (obj.has("position_ms") && !obj.isNull("position_ms")) {
                        obj.optLong("position_ms", -1L).takeIf { it >= 0L }
                    } else {
                        null
                    }
                    if (EcosystemNotificationListener.dispatchMediaTransportAction(this, action, posMs)) {
                        return
                    }
                    val audio = getSystemService(Context.AUDIO_SERVICE) as? AudioManager ?: return
                    val keyCode = QuickActionHelpers.mapMediaControlActionToKeyCode(action)
                    if (keyCode != null) {
                        audio.dispatchMediaKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, keyCode))
                        audio.dispatchMediaKeyEvent(KeyEvent(KeyEvent.ACTION_UP, keyCode))
                        return
                    }
                    when (action) {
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
                        "volume_mute" -> {
                            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                                audio.adjustStreamVolume(
                                    AudioManager.STREAM_MUSIC,
                                    AudioManager.ADJUST_TOGGLE_MUTE,
                                    AudioManager.FLAG_SHOW_UI
                                )
                            }
                        }
                        "set_volume" -> {
                            val vol = obj.optDouble("volume", Double.NaN)
                            if (!vol.isNaN()) {
                                val max = audio.getStreamMaxVolume(AudioManager.STREAM_MUSIC).coerceAtLeast(1)
                                val idx = (vol.coerceIn(0.0, 1.0) * max).toInt().coerceIn(0, max)
                                audio.setStreamVolume(AudioManager.STREAM_MUSIC, idx, AudioManager.FLAG_SHOW_UI)
                            }
                        }
                    }
                }

                "device_quick_action" -> {
                    if (!state.authenticated) return
                    val target = obj.optString("target", "")
                    val myRole = if (isRunningOnTv()) "tv" else "phone"
                    if (target.isNotEmpty() && target != myRole) return
                    handleQuickAction(obj.optString("action", ""))
                }

                "storage_list_request" -> {
                    if (!state.authenticated || isRunningOnTv()) return
                    if (obj.optString("action", "list") == "list") {
                        val reqId = obj.optString("request_id", "")
                        val folder = obj.optString("folder", "camera")
                        val limit = obj.optInt("limit", 40)
                        Thread {
                            val (entries, err) = PhoneStorageHelper.listFolder(folder, limit)
                            val resp = JSONObject()
                                .put("type", "storage_list_response")
                                .put("device_id", currentDeviceId(this))
                                .put("timestamp", System.currentTimeMillis())
                                .put("request_id", reqId)
                                .put("folder", folder)
                                .put("entries", entries)
                            if (err != null) resp.put("error", err)
                            broadcastToAllPeers(resp.toString())
                        }.start()
                    }
                }

                "storage_mount_control" -> {
                    if (!state.authenticated || isRunningOnTv()) return
                    val act = obj.optString("action", "status")
                    val peerIp = state.currentUrl?.let {
                        try { java.net.URI(it).host } catch (_: Exception) { null }
                    }
                    when (act) {
                        "start" -> {
                            val snap = webDavServer.start(bindPort = 0, allowedPeerIp = peerIp)
                            sendWebDavStatusToPeer(ws, state, snap)
                            refreshStatusNotification()
                        }
                        "stop" -> {
                            webDavServer.stop()
                            val snap = webDavServer.statusSnapshot(includeToken = false)
                            sendWebDavStatusToPeer(ws, state, snap)
                            refreshStatusNotification()
                        }
                        else -> {
                            val snap = webDavServer.statusSnapshot(includeToken = true)
                            sendWebDavStatusToPeer(ws, state, snap)
                        }
                    }
                }

                "trust_circle_sync" -> {
                    if (!state.authenticated) return
                    handleTrustCircleSync(obj)
                }

                "tv_voice_search" -> {
                    if (!state.authenticated || isRunningOnTv()) return
                    // When Flutter foreground UI is active, it owns `tv_voice_search` to avoid double mic grabs.
                    if (MainActivity.platformChannel != null) return
                    val act = obj.optString("action", "")
                    val sid = obj.optString("session_id", "").ifBlank { "vs-bg" }
                    val lang = obj.optString("language", "auto")
                    when (act) {
                        "listen" -> {
                            val hasMic = ContextCompat.checkSelfPermission(
                                this,
                                Manifest.permission.RECORD_AUDIO
                            ) == PackageManager.PERMISSION_GRANTED
                            if (!hasMic) {
                                val unavail = JSONObject()
                                    .put("type", "tv_voice_search")
                                    .put("device_id", currentDeviceId(this))
                                    .put("timestamp", System.currentTimeMillis())
                                    .put("action", "unavailable")
                                    .put("session_id", sid)
                                    .put("message", "Open Ecosystem on Phone to grant Microphone")
                                    .toString()
                                sendEncrypted(ws, state.channel ?: return, unavail)
                                return
                            }
                            var peakDb = -90.0
                            TvVoiceRecognizer.startListening(this, sid, lang) { ev ->
                                val kind = ev["event"] as? String ?: return@startListening
                                val payload = JSONObject()
                                    .put("type", "tv_voice_search")
                                    .put("device_id", currentDeviceId(this))
                                    .put("timestamp", System.currentTimeMillis())
                                    .put("session_id", sid)
                                when (kind) {
                                    "rms" -> {
                                        val db = (ev["rmsDb"] as? Number)?.toDouble() ?: -60.0
                                        if (db > peakDb) peakDb = db
                                        payload.put("action", "rms").put("rms_db", db).put("mic_source", "phone")
                                    }
                                    "partial" -> {
                                        payload.put("action", "partial")
                                            .put("query", ev["query"] as? String ?: "")
                                            .put("mic_source", "phone")
                                    }
                                    "result" -> {
                                        payload.put("action", "submit")
                                            .put("query", ev["query"] as? String ?: "")
                                            .put("mic_source", "phone")
                                            .put("rms_db", peakDb)
                                    }
                                    "error" -> {
                                        payload.put("action", "unavailable")
                                            .put("message", ev["message"] as? String ?: "Speech error")
                                    }
                                    else -> return@startListening
                                }
                                state.channel?.let { ch -> sendEncrypted(ws, ch, payload.toString()) }
                            }
                        }
                        "transcribe_pcm" -> {
                            val b64 = obj.optString("audio_pcm_b64", "")
                            val sr = obj.optInt("sample_rate", 16000)
                            val pcm = try { Base64.decode(b64, Base64.DEFAULT) } catch (_: Exception) { ByteArray(0) }
                            TvVoiceRecognizer.transcribePcm(this, sid, pcm, sr, lang) { q, err ->
                                val resp = JSONObject()
                                    .put("type", "tv_voice_search")
                                    .put("device_id", currentDeviceId(this))
                                    .put("timestamp", System.currentTimeMillis())
                                    .put("action", "transcribe_result")
                                    .put("session_id", sid)
                                    .put("mic_source", "pc")
                                    .put("query", q ?: "")
                                if (err != null) resp.put("message", err)
                                state.channel?.let { ch -> sendEncrypted(ws, ch, resp.toString()) }
                            }
                        }
                        "stop" -> TvVoiceRecognizer.stopListening()
                    }
                }

                "text_input" -> {
                    if (!state.authenticated) return
                    val target = obj.optString("target", "").ifBlank { null }
                    if (!isMessageTargetedAtThisDevice(target, allowBlank = isRunningOnTv())) return
                    val text = obj.optString("text", "")
                    if (text.isNotEmpty()) {
                        remoteInputExecutor.execute {
                            val srv = localServer
                            if (isRunningOnTv() && srv != null) {
                                srv.injectRemoteText(text)
                            } else {
                                fastInputClient.injectText(text)
                            }
                        }
                    }
                }

                "launch_app" -> {
                    if (!state.authenticated) return
                    val target = obj.optString("target", "").ifBlank { null }
                    if (!isMessageTargetedAtThisDevice(target, allowBlank = true)) return
                    val pkg = obj.optString("package_name", "")
                    if (pkg.isNotEmpty() && pkg.contains('.') &&
                        pkg.all { it.isLetterOrDigit() || it == '.' || it == '_' }
                    ) {
                        val srv = localServer
                        if (isRunningOnTv() && srv != null) {
                            srv.launchAppOnDevice(pkg)
                        } else {
                            remoteInputExecutor.execute {
                                if (!fastInputClient.launchApp(pkg)) {
                                    mainHandler.post {
                                        val launch = packageManager.getLeanbackLaunchIntentForPackage(pkg)
                                            ?: packageManager.getLaunchIntentForPackage(pkg)
                                        if (launch != null) {
                                            launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                                            try {
                                                startActivity(launch)
                                            } catch (_: Exception) {
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        } catch (_: Exception) {
        }
    }

    private fun startAudioStream(sampleRate: Int, channels: Int): Boolean {
        val pcUrl = peers["pc"]?.currentUrl
            ?: getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE).getString("pc_ws_url", null)
            ?: return false
        stopAudioStream()
        val player = AudioStreamPlayer(
            context = this,
            wsUrl = pcUrl,
            deviceId = currentDeviceId(this),
            securityStore = securityStore,
            sampleRate = sampleRate,
            channels = channels
        )
        audioPlayer = player
        player.start()
        return true
    }

    private fun stopAudioStream() {
        audioPlayer?.stop()
        audioPlayer = null
    }

    @Synchronized
    private fun startContinuityCamera(width: Int, height: Int, fps: Int, facing: String): Boolean {
        if (cameraStreamer?.isRunning() == true) return true
        val pcUrl = peers["pc"]?.currentUrl
            ?: getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE).getString("pc_ws_url", null)
            ?: return false
        stopContinuityCamera()
        val streamer = ContinuityCameraStreamer(
            context = this,
            wsUrl = pcUrl,
            deviceId = currentDeviceId(this),
            securityStore = securityStore,
            requestedWidth = width,
            requestedHeight = height,
            fps = fps,
            initialFacing = facing
        )
        val ok = streamer.start()
        if (ok) {
            pendingPreviewSurface?.let { streamer.attachPreviewSurface(it) }
            cameraStreamer = streamer
            cameraWidth = width
            cameraHeight = height
            cameraFps = fps
            cameraFacing = if (facing == "front") "front" else "back"
            refreshStatusNotification()
        }
        return ok
    }

    @Synchronized
    private fun stopContinuityCamera() {
        val wasRunning = cameraStreamer != null
        cameraStreamer?.stop()
        cameraStreamer = null
        if (wasRunning) {
            refreshStatusNotification()
        }
    }

    @Synchronized
    private fun startContinuityMic(sampleRate: Int, channels: Int): Boolean {
        if (micStreamer?.isRunning() == true) return true
        val pcUrl = peers["pc"]?.currentUrl
            ?: getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE).getString("pc_ws_url", null)
            ?: return false
        stopContinuityMic()
        val streamer = ContinuityMicStreamer(
            context = this,
            wsUrl = pcUrl,
            deviceId = currentDeviceId(this),
            securityStore = securityStore,
            sampleRate = sampleRate,
            channels = channels
        )
        val ok = streamer.start()
        if (ok) {
            micStreamer = streamer
        }
        return ok
    }

    @Synchronized
    private fun stopContinuityMic() {
        micStreamer?.stop()
        micStreamer = null
    }

    private fun sendTelemetrySnapshot() {
        try {
            val myRole = if (isRunningOnTv()) "tv" else "phone"
            var pct = 100
            var charging = isRunningOnTv()
            if (!isRunningOnTv()) {
                val intent = registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
                if (intent != null) {
                    val level = intent.getIntExtra(BatteryManager.EXTRA_LEVEL, -1)
                    val scale = intent.getIntExtra(BatteryManager.EXTRA_SCALE, 100)
                    if (level >= 0 && scale > 0) {
                        pct = ((level * 100) / scale).coerceIn(0, 100)
                    }
                    val status = intent.getIntExtra(BatteryManager.EXTRA_STATUS, -1)
                    charging = status == BatteryManager.BATTERY_STATUS_CHARGING ||
                        status == BatteryManager.BATTERY_STATUS_FULL
                }
            }
            val rssi = try {
                val wm = applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
                @Suppress("DEPRECATION")
                val info = wm.connectionInfo
                if (info != null && info.rssi in -127..0) info.rssi else null
            } catch (_: Exception) {
                null
            }
            val freeMb = try {
                val stat = StatFs(Environment.getDataDirectory().path)
                (stat.availableBytes / (1024L * 1024L)).coerceAtLeast(0L)
            } catch (_: Exception) {
                null
            }
            val obj = JSONObject()
                .put("type", "device_telemetry")
                .put("device_id", currentDeviceId(this))
                .put("timestamp", System.currentTimeMillis())
                .put("device_type", myRole)
                .put("battery_pct", pct)
                .put("charging", charging)
            if (rssi != null) obj.put("wifi_rssi", rssi)
            if (freeMb != null) obj.put("storage_free_mb", freeMb)
            broadcastToAllPeers(obj.toString())
        } catch (_: Exception) {
        }
    }

    private var torchEnabled: Boolean = false

    private fun handleQuickAction(action: String) {
        try {
            when (action) {
                "toggle_flashlight" -> {
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                        val cm = getSystemService(Context.CAMERA_SERVICE) as android.hardware.camera2.CameraManager
                        val camId = cm.cameraIdList.firstOrNull { id ->
                            cm.getCameraCharacteristics(id)
                                .get(android.hardware.camera2.CameraCharacteristics.FLASH_INFO_AVAILABLE) == true
                        }
                        if (camId != null) {
                            torchEnabled = !torchEnabled
                            cm.setTorchMode(camId, torchEnabled)
                        }
                    }
                }
                "toggle_dnd" -> {
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                        val nm = getSystemService(NotificationManager::class.java)
                        if (nm.isNotificationPolicyAccessGranted) {
                            val next = if (nm.currentInterruptionFilter == NotificationManager.INTERRUPTION_FILTER_ALL) {
                                NotificationManager.INTERRUPTION_FILTER_PRIORITY
                            } else {
                                NotificationManager.INTERRUPTION_FILTER_ALL
                            }
                            nm.setInterruptionFilter(next)
                        } else {
                            mainHandler.post {
                                val i = Intent(android.provider.Settings.ACTION_NOTIFICATION_POLICY_ACCESS_SETTINGS).apply {
                                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                                }
                                startActivity(i)
                            }
                        }
                    }
                }
                "volume_up" -> {
                    val am = getSystemService(Context.AUDIO_SERVICE) as android.media.AudioManager
                    am.adjustStreamVolume(
                        android.media.AudioManager.STREAM_MUSIC,
                        android.media.AudioManager.ADJUST_RAISE,
                        android.media.AudioManager.FLAG_SHOW_UI
                    )
                }
                "volume_down" -> {
                    val am = getSystemService(Context.AUDIO_SERVICE) as android.media.AudioManager
                    am.adjustStreamVolume(
                        android.media.AudioManager.STREAM_MUSIC,
                        android.media.AudioManager.ADJUST_LOWER,
                        android.media.AudioManager.FLAG_SHOW_UI
                    )
                }
                "volume_mute" -> {
                    val am = getSystemService(Context.AUDIO_SERVICE) as android.media.AudioManager
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                        am.adjustStreamVolume(
                            android.media.AudioManager.STREAM_MUSIC,
                            android.media.AudioManager.ADJUST_TOGGLE_MUTE,
                            android.media.AudioManager.FLAG_SHOW_UI
                        )
                    }
                }
                "open_hotspot_settings" -> {
                    mainHandler.post {
                        val intent = Intent(android.provider.Settings.ACTION_WIRELESS_SETTINGS).apply {
                            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                        }
                        startActivity(intent)
                    }
                }
            }
        } catch (_: Exception) {
        }
    }

    private fun handleTrustCircleSync(obj: JSONObject) {
        try {
            val circleId = obj.optString("circle_id", "")
            val circlePub = obj.optString("circle_pubkey", "")
            val crlVersion = obj.optLong("crl_version", 0L)
            if (securityStore.applyTrustCircleSync(obj).isSuccess) {
                getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE).edit()
                    .putString("trust_circle_id", circleId)
                    .putString("trust_circle_pubkey", circlePub)
                    .putLong("trust_circle_crl_version", crlVersion)
                    .apply()
            }
        } catch (_: Exception) {
        }
    }

    private fun triggerCameraCaptureToPc(mode: String, facing: String): Boolean {
        if (isRunningOnTv()) return false
        val wasStreaming = cameraStreamer?.isRunning() == true
        if (wasStreaming) {
            stopContinuityCamera()
        }
        ContinuityCameraStreamer.captureSinglePhoto(this, mode, facing) { jpegBytes, filename ->
            if (jpegBytes != null && jpegBytes.isNotEmpty()) {
                val b64 = CryptoPrimitives.encodeBase64(jpegBytes)
                val payload = JSONObject()
                    .put("type", "camera_capture")
                    .put("device_id", currentDeviceId(this))
                    .put("timestamp", System.currentTimeMillis())
                    .put("action", "result")
                    .put("mode", mode)
                    .put("facing", facing)
                    .put("image_b64", b64)
                    .put("filename", filename)
                    .toString()
                broadcastToAllPeers(payload)
            }
        }
        return true
    }

    private fun ensureNotificationChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val manager = getSystemService(NotificationManager::class.java)
            val channel = NotificationChannel(
                CHANNEL_ID,
                "Ecosystem Persistent Mesh",
                NotificationManager.IMPORTANCE_LOW
            )
            manager.createNotificationChannel(channel)

            val handoffChannel = NotificationChannel(
                HANDOFF_CHANNEL_ID,
                "Ecosystem Handoff",
                NotificationManager.IMPORTANCE_HIGH
            )
            manager.createNotificationChannel(handoffChannel)
        }
    }

    private fun postHandoffNotification(title: String, url: String, positionMs: Long? = null) {
        mainHandler.post {
            try {
                val viewIntent = Intent(Intent.ACTION_VIEW, Uri.parse(url)).apply {
                    flags = Intent.FLAG_ACTIVITY_NEW_TASK
                }
                val pending = PendingIntent.getActivity(
                    this,
                    url.hashCode(),
                    viewIntent,
                    PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
                )
                val builder = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                    Notification.Builder(this, HANDOFF_CHANNEL_ID)
                } else {
                    @Suppress("DEPRECATION")
                    Notification.Builder(this)
                }
                val atSuffix = if (positionMs != null && positionMs >= 1000L) {
                    " at ${HandoffUrlHelper.formatTimestamp(positionMs)}"
                } else {
                    ""
                }
                val heading = if (title.isNotEmpty()) "Continue: $title$atSuffix" else "Continue from PC$atSuffix"
                val notif = builder
                    .setContentTitle(heading)
                    .setContentText(url)
                    .setSmallIcon(android.R.drawable.ic_menu_share)
                    .setAutoCancel(true)
                    .setContentIntent(pending)
                    .build()
                val manager = getSystemService(NotificationManager::class.java)
                manager.notify(HANDOFF_NOTIFICATION_BASE_ID + (url.hashCode() and 0x1F), notif)
            } catch (_: Exception) {
            }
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
        builder
            .setContentTitle("Ecosystem Mesh")
            .setContentText(contentText)
            .setSmallIcon(android.R.drawable.stat_notify_sync)
            .setContentIntent(pending)
            .setOngoing(true)
        if (!isRunningOnTv() && Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            val pushClipIntent = Intent(this, MainActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or
                    Intent.FLAG_ACTIVITY_NEW_TASK or
                    Intent.FLAG_ACTIVITY_CLEAR_TOP
                putExtra(MainActivity.EXTRA_LAUNCH_ACTION, "send_clipboard")
            }
            val pushClipPending = MainActivity.createBalSafeActivityPendingIntent(
                this,
                8951,
                pushClipIntent
            )
            builder.addAction(
                Notification.Action.Builder(
                    android.R.drawable.ic_menu_share,
                    "Push Clipboard",
                    pushClipPending
                ).build()
            )
        }
        return builder.build()
    }

    private fun buildWebDavStatusEnvelope(snap: WebDavStorageServer.StatusSnapshot): String {
        val rootsArr = JSONArray()
        for (r in snap.roots) rootsArr.put(r)
        val obj = JSONObject()
            .put("type", "storage_mount_status")
            .put("device_id", currentDeviceId(this))
            .put("timestamp", System.currentTimeMillis())
            .put("active", snap.active)
            .put("protocol", "webdav")
            .put("roots", rootsArr)
            .put("all_files_granted", isAllFilesAccessGranted())
        if (snap.active && snap.port > 0) {
            obj.put("port", snap.port)
            obj.put("username", snap.username)
            if (!snap.token.isNullOrEmpty()) {
                obj.put("token", snap.token)
            }
        }
        if (!snap.error.isNullOrEmpty()) {
            obj.put("error", snap.error)
        }
        return obj.toString()
    }

    private fun sendWebDavStatusToPeer(
        ws: WebSocket,
        state: PeerSocketState,
        snap: WebDavStorageServer.StatusSnapshot,
    ) {
        val ch = state.channel ?: return
        if (!state.connected || !state.authenticated) return
        sendEncrypted(ws, ch, buildWebDavStatusEnvelope(snap))
    }

    private fun sendWebDavStatusToPc(snap: WebDavStorageServer.StatusSnapshot) {
        val pc = peers["pc"] ?: return
        val ws = pc.socket ?: return
        val ch = pc.channel ?: return
        if (!pc.connected || !pc.authenticated) return
        sendEncrypted(ws, ch, buildWebDavStatusEnvelope(snap))
    }
}
