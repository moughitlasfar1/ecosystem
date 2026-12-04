package com.ecosystem.client

import android.app.Activity
import android.app.UiModeManager
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.provider.OpenableColumns
import android.provider.Settings
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody
import okio.BufferedSink
import okio.source
import java.net.URLEncoder
import java.util.concurrent.TimeUnit

class MainActivity : FlutterActivity() {
    companion object {
        const val CHANNEL = "com.ecosystem.client/platform"
        private const val REQ_PICK_FILE = 8901

        @Volatile
        var platformChannel: MethodChannel? = null
    }

    private var pendingUploadResult: MethodChannel.Result? = null
    private var pendingUploadBaseUrl: String = ""
    private var pendingUploadTarget: String = "pc"
    private var pendingUploadAuthToken: String = ""
    private val mainHandler = Handler(Looper.getMainLooper())
    private val uploadClient = OkHttpClient.Builder()
        .connectTimeout(15, TimeUnit.SECONDS)
        .writeTimeout(0, TimeUnit.SECONDS)
        .readTimeout(120, TimeUnit.SECONDS)
        .build()

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        val channel = MethodChannel(flutterEngine.dartExecutor.binaryMessenger, CHANNEL)
        platformChannel = channel

        channel.setMethodCallHandler { call, result ->
            when (call.method) {
                "isAndroidTv" -> {
                    val uiModeManager = getSystemService(Context.UI_MODE_SERVICE) as UiModeManager
                    val isTvMode = uiModeManager.currentModeType == Configuration.UI_MODE_TYPE_TELEVISION
                    val hasLeanback = packageManager.hasSystemFeature(PackageManager.FEATURE_LEANBACK)
                    result.success(isTvMode || hasLeanback)
                }

                "startClipboardService" -> {
                    val deviceId = call.argument<String>("deviceId")
                    val privateSeedB64 = call.argument<String>("privateSeedB64")
                    if (!deviceId.isNullOrBlank()) {
                        EcosystemClipboardService.syncIdentity(this, deviceId, privateSeedB64)
                    }
                    val intent = Intent(this, EcosystemClipboardService::class.java)
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                        startForegroundService(intent)
                    } else {
                        startService(intent)
                    }
                    result.success(true)
                }

                "getLocalServerInfo" -> {
                    result.success(EcosystemClipboardService.getLocalServerInfo(this))
                }

                "enableLocalPairing" -> {
                    result.success(EcosystemClipboardService.enableLocalPairing(this))
                }

                "disableLocalPairing" -> {
                    EcosystemClipboardService.disableLocalPairing(this)
                    result.success(true)
                }

                "rotateLocalPin" -> {
                    result.success(EcosystemClipboardService.enableLocalPairing(this))
                }

                "revokeLocalPeer" -> {
                    val peerId = call.argument<String>("deviceId") ?: ""
                    result.success(EcosystemClipboardService.revokeLocalPeer(this, peerId))
                }

                "savePinnedServerKey" -> {
                    val serverId = call.argument<String>("serverDeviceId") ?: ""
                    val serverPub = call.argument<String>("serverPublicKey") ?: ""
                    if (serverId.isNotBlank() && serverPub.isNotBlank()) {
                        EcosystemClipboardService.savePinnedServerKey(this, serverId, serverPub)
                    }
                    result.success(true)
                }

                "configureBackgroundLink" -> {
                    val role = call.argument<String>("role") ?: "pc"
                    val wsUrl = call.argument<String>("wsUrl") ?: ""
                    val host = call.argument<String>("host") ?: ""
                    val port = call.argument<Int>("port") ?: 8900
                    val deviceId = call.argument<String>("deviceId") ?: "phone-bg"
                    val peerName = call.argument<String>("peerName") ?: "Ecosystem Peer"
                    val privateSeedB64 = call.argument<String>("privateSeedB64")

                    EcosystemClipboardService.savePeerConfig(
                        this,
                        role = role,
                        wsUrl = wsUrl,
                        host = host,
                        port = port,
                        deviceId = deviceId,
                        peerName = peerName,
                        privateSeedB64 = privateSeedB64
                    )
                    result.success(true)
                }

                "getSavedPeer" -> {
                    val role = call.argument<String>("role") ?: "pc"
                    result.success(EcosystemClipboardService.getSavedPeer(this, role))
                }

                "pickAndUploadFile" -> {
                    val baseUrl = call.argument<String>("baseUrl") ?: ""
                    val target = call.argument<String>("target") ?: "pc"
                    val authToken = call.argument<String>("authToken") ?: ""
                    if (baseUrl.isBlank()) {
                        result.error("NO_HOST", "Not connected to peer", null)
                        return@setMethodCallHandler
                    }
                    if (authToken.isBlank()) {
                        result.error("UNAUTHENTICATED", "Pair and authenticate with peer before transferring files", null)
                        return@setMethodCallHandler
                    }
                    pendingUploadResult?.error("CANCELLED", "Replaced by new picker", null)
                    pendingUploadResult = result
                    pendingUploadBaseUrl = baseUrl.trimEnd('/')
                    pendingUploadTarget = target
                    pendingUploadAuthToken = authToken

                    val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
                        addCategory(Intent.CATEGORY_OPENABLE)
                        type = "*/*"
                    }
                    startActivityForResult(intent, REQ_PICK_FILE)
                }

                "setClipboardText" -> {
                    val text = call.argument<String>("text") ?: ""
                    EcosystemClipboardService.lastRemoteText = text
                    val clipboard = getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
                    clipboard.setPrimaryClip(ClipData.newPlainText("EcosystemSync", text))
                    result.success(true)
                }

                "openNotificationListenerSettings" -> {
                    val intent = Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS)
                    intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                    startActivity(intent)
                    result.success(true)
                }

                "isNotificationAccessEnabled" -> {
                    val enabled = Settings.Secure.getString(
                        contentResolver,
                        "enabled_notification_listeners"
                    ) ?: ""
                    result.success(enabled.contains(packageName))
                }

                "requestIgnoreBatteryOptimizations" -> {
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                        val pm = getSystemService(Context.POWER_SERVICE) as PowerManager
                        if (!pm.isIgnoringBatteryOptimizations(packageName)) {
                            val intent = Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS)
                            intent.data = Uri.parse("package:$packageName")
                            startActivity(intent)
                        }
                    }
                    result.success(true)
                }

                else -> result.notImplemented()
            }
        }
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode != REQ_PICK_FILE) return

        val callback = pendingUploadResult
        pendingUploadResult = null
        if (callback == null) return

        val uri = if (resultCode == Activity.RESULT_OK) data?.data else null
        if (uri == null) {
            callback.success(mapOf("cancelled" to true))
            return
        }

        val baseUrl = pendingUploadBaseUrl
        val target = pendingUploadTarget
        val authToken = pendingUploadAuthToken

        Thread {
            try {
                val (fileName, fileSize) = queryFileMeta(uri)
                val encodedName = URLEncoder.encode(fileName, "UTF-8")
                val url = "$baseUrl/upload?name=$encodedName&target=$target"

                val body = object : RequestBody() {
                    override fun contentType() = "application/octet-stream".toMediaType()
                    override fun contentLength(): Long = fileSize
                    override fun writeTo(sink: BufferedSink) {
                        val input = contentResolver.openInputStream(uri)
                            ?: throw IllegalStateException("Cannot open selected file")
                        input.use { stream ->
                            sink.writeAll(stream.source())
                        }
                    }
                }

                val request = Request.Builder()
                    .url(url)
                    .header("Authorization", "Bearer $authToken")
                    .post(body)
                    .build()
                uploadClient.newCall(request).execute().use { resp ->
                    val respText = resp.body?.string() ?: ""
                    mainHandler.post {
                        if (resp.isSuccessful) {
                            callback.success(
                                mapOf(
                                    "cancelled" to false,
                                    "filename" to fileName,
                                    "size_bytes" to fileSize,
                                    "target" to target,
                                    "response" to respText
                                )
                            )
                        } else {
                            callback.error("UPLOAD_HTTP_${resp.code}", respText, null)
                        }
                    }
                }
            } catch (e: Exception) {
                mainHandler.post {
                    callback.error("UPLOAD_FAILED", e.message ?: e.toString(), null)
                }
            }
        }.start()
    }

    private fun queryFileMeta(uri: Uri): Pair<String, Long> {
        var name = "shared_file.bin"
        var size = -1L
        contentResolver.query(uri, null, null, null, null)?.use { cursor ->
            if (cursor.moveToFirst()) {
                val nameIdx = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                val sizeIdx = cursor.getColumnIndex(OpenableColumns.SIZE)
                if (nameIdx >= 0) {
                    name = cursor.getString(nameIdx) ?: name
                }
                if (sizeIdx >= 0 && !cursor.isNull(sizeIdx)) {
                    size = cursor.getLong(sizeIdx)
                }
            }
        }
        return Pair(name, size)
    }
}
