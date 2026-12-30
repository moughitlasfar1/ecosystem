package com.ecosystem.client

import android.Manifest
import android.app.Activity
import android.app.ActivityOptions
import android.app.PendingIntent
import android.app.UiModeManager
import android.content.ClipData
import android.content.ClipboardManager
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.media.AudioManager
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.provider.MediaStore
import android.provider.OpenableColumns
import android.provider.Settings
import android.util.Base64
import android.webkit.MimeTypeMap
import android.widget.Toast
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel
import java.io.File
import java.io.FileOutputStream

class MainActivity : FlutterActivity() {
    companion object {
        const val CHANNEL = "com.ecosystem.client/platform"
        const val EXTRA_LAUNCH_ACTION = "ecosystem_launch_action"
        const val EXTRA_PAIR_HOST = "ecosystem_pair_host"
        const val EXTRA_PAIR_PORT = "ecosystem_pair_port"
        const val EXTRA_PAIR_PIN = "ecosystem_pair_pin"
        private const val REQ_PICK_FILE = 8901

        @Volatile
        var platformChannel: MethodChannel? = null

        private val uiHandler = Handler(Looper.getMainLooper())

        fun dispatchNativeControlAction(payload: Map<String, Any?>): Boolean {
            val ch = platformChannel ?: return false
            uiHandler.post {
                try {
                    ch.invokeMethod("onNativeControlAction", payload)
                } catch (_: Exception) {
                }
            }
            return true
        }

        fun createBalSafeActivityPendingIntent(
            context: Context,
            requestCode: Int,
            intent: Intent
        ): PendingIntent {
            val flags = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
            return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                val opts = ActivityOptions.makeBasic()
                    .setPendingIntentCreatorBackgroundActivityStartMode(
                        ActivityOptions.MODE_BACKGROUND_ACTIVITY_START_ALLOWED
                    )
                PendingIntent.getActivity(context, requestCode, intent, flags, opts.toBundle())
            } else {
                PendingIntent.getActivity(context, requestCode, intent, flags)
            }
        }
    }

    private var pendingPickResult: MethodChannel.Result? = null
    private var pendingCameraResult: MethodChannel.Result? = null
    private var pendingCameraFacing: String = "back"
    private var pendingCameraWidth: Int = 1280
    private var pendingCameraHeight: Int = 720
    private var pendingCameraFps: Int = 30
    private var pendingMicResult: MethodChannel.Result? = null
    private var pendingVoiceResult: MethodChannel.Result? = null
    private var pendingPostNotifResult: MethodChannel.Result? = null
    private var pendingPhoneStateResult: MethodChannel.Result? = null
    private var pendingVoiceSessionId: String = ""
    private var pendingVoiceLanguage: String? = null
    private val pendingSharedPaths = mutableListOf<String>()
    private var pendingSharedFileTarget: String = ""
    private val pendingSharedTexts = mutableListOf<Map<String, String>>()
    private var pendingLaunchAction: String? = null
    private var pendingPairHubPayload: Map<String, Any>? = null
    private var pendingClipboardSendOnFocus: Boolean = false
    private var lastAutoSyncedClipboardHash: String? = null
    private val mainHandler = Handler(Looper.getMainLooper())

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        flutterEngine.platformViewsController.registry.registerViewFactory(
            "com.ecosystem.client/webcam_preview",
            WebcamPreviewViewFactory()
        )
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

                "pickFileToCache" -> {
                    pendingPickResult?.error("CANCELLED", "Replaced by new picker", null)
                    pendingPickResult = result
                    val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
                        addCategory(Intent.CATEGORY_OPENABLE)
                        type = "*/*"
                    }
                    startActivityForResult(intent, REQ_PICK_FILE)
                }

                "setClipboardText" -> {
                    val text = call.argument<String>("text") ?: ""
                    val hash = computeSha256Hex(text)
                    EcosystemClipboardService.lastRemoteText = text
                    EcosystemClipboardService.lastRemoteHash = hash
                    EcosystemClipboardService.lastObservedLocalClipHash = hash
                    lastAutoSyncedClipboardHash = hash
                    val clipboard = getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
                    clipboard.setPrimaryClip(ClipData.newPlainText("EcosystemSync", text))
                    result.success(true)
                }

                "saveFileToDownloads" -> {
                    val sourcePath = call.argument<String>("sourcePath") ?: ""
                    val rawName = call.argument<String>("fileName") ?: "file.bin"
                    val declaredMime = call.argument<String>("mimeType")
                    Thread {
                        val saved = saveFileToDownloadsDir(sourcePath, rawName, declaredMime)
                        uiHandler.post {
                            if (saved != null) {
                                result.success(saved)
                            } else {
                                result.error("SAVE_FAILED", "Could not save file to Downloads/Ecosystem", null)
                            }
                        }
                    }.start()
                }

                "openNotificationListenerSettings" -> {
                    try {
                        val intent = Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS)
                        intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                        startActivity(intent)
                        result.success(true)
                    } catch (_: Exception) {
                        try {
                            startActivity(
                                Intent(Settings.ACTION_SETTINGS).apply {
                                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                                }
                            )
                        } catch (_: Exception) {
                        }
                        result.success(false)
                    }
                }

                "isNotificationAccessEnabled" -> {
                    val enabled = Settings.Secure.getString(
                        contentResolver,
                        "enabled_notification_listeners"
                    ) ?: ""
                    result.success(enabled.contains(packageName))
                }

                "isIgnoringBatteryOptimizations" -> {
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                        val pm = getSystemService(Context.POWER_SERVICE) as PowerManager
                        result.success(pm.isIgnoringBatteryOptimizations(packageName))
                    } else {
                        result.success(true)
                    }
                }

                "isPostNotificationsGranted" -> {
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                        val granted = ContextCompat.checkSelfPermission(
                            this,
                            Manifest.permission.POST_NOTIFICATIONS
                        ) == PackageManager.PERMISSION_GRANTED
                        result.success(granted)
                    } else {
                        result.success(true)
                    }
                }

                "requestPostNotificationsPermission" -> {
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                        val granted = ContextCompat.checkSelfPermission(
                            this,
                            Manifest.permission.POST_NOTIFICATIONS
                        ) == PackageManager.PERMISSION_GRANTED
                        if (granted) {
                            result.success(true)
                        } else {
                            pendingPostNotifResult = result
                            ActivityCompat.requestPermissions(
                                this,
                                arrayOf(Manifest.permission.POST_NOTIFICATIONS),
                                8906
                            )
                        }
                    } else {
                        result.success(true)
                    }
                }

                "setNotificationPackageAllowed" -> {
                    val pkg = call.argument<String>("packageName") ?: ""
                    val allow = call.argument<Boolean>("allow") ?: false
                    if (pkg.isNotBlank()) {
                        EcosystemNotificationListener.setPackageAllowed(this, pkg, allow)
                    }
                    result.success(true)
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

                "consumePendingSharedFiles" -> {
                    val out = ArrayList(pendingSharedPaths)
                    val target = pendingSharedFileTarget
                    pendingSharedPaths.clear()
                    pendingSharedFileTarget = ""
                    if (out.isEmpty()) {
                        result.success(emptyList<String>())
                    } else if (target.isNotEmpty()) {
                        result.success(mapOf("paths" to out, "target" to target))
                    } else {
                        result.success(out)
                    }
                }

                "consumePendingSharedText" -> {
                    val out = ArrayList(pendingSharedTexts)
                    pendingSharedTexts.clear()
                    result.success(out)
                }

                "deleteCachedShareFile" -> {
                    val path = call.argument<String>("path") ?: ""
                    val cacheRoot = File(cacheDir, "shared_inbox").canonicalPath
                    val target = File(path)
                    val deleted = try {
                        target.canonicalPath.startsWith(cacheRoot) && target.delete()
                    } catch (_: Exception) {
                        false
                    }
                    result.success(deleted)
                }

                "requestCameraPermission" -> {
                    val granted = ContextCompat.checkSelfPermission(
                        this,
                        Manifest.permission.CAMERA
                    ) == PackageManager.PERMISSION_GRANTED
                    if (!granted) {
                        ActivityCompat.requestPermissions(
                            this,
                            arrayOf(Manifest.permission.CAMERA),
                            8902
                        )
                    }
                    result.success(granted)
                }

                "startContinuityCamera" -> {
                    val facing = call.argument<String>("facing") ?: "back"
                    val width = (call.argument<Int>("width") ?: 1280).coerceIn(640, 1920)
                    val height = (call.argument<Int>("height") ?: 720).coerceIn(480, 1080)
                    val fps = (call.argument<Int>("fps") ?: 30).coerceIn(10, 30)
                    val granted = ContextCompat.checkSelfPermission(
                        this,
                        Manifest.permission.CAMERA
                    ) == PackageManager.PERMISSION_GRANTED
                    if (!granted) {
                        pendingCameraResult?.success(false)
                        pendingCameraResult = result
                        pendingCameraFacing = facing
                        pendingCameraWidth = width
                        pendingCameraHeight = height
                        pendingCameraFps = fps
                        ActivityCompat.requestPermissions(
                            this,
                            arrayOf(Manifest.permission.CAMERA),
                            8902
                        )
                    } else {
                        result.success(EcosystemClipboardService.startCameraStream(facing, width, height, fps))
                    }
                }

                "getContinuityCameraStatus" -> {
                    result.success(EcosystemClipboardService.getCameraStreamStatusMap())
                }

                "stopContinuityCamera" -> {
                    EcosystemClipboardService.stopCameraStream()
                    result.success(true)
                }

                "switchCameraLens" -> {
                    EcosystemClipboardService.switchCameraLens()
                    result.success(true)
                }

                "startAudioReceive" -> {
                    result.success(EcosystemClipboardService.startAudioReceive())
                }

                "stopAudioReceive" -> {
                    EcosystemClipboardService.stopAudioReceive()
                    result.success(true)
                }

                "startContinuityMic" -> {
                    val granted = ContextCompat.checkSelfPermission(
                        this,
                        Manifest.permission.RECORD_AUDIO
                    ) == PackageManager.PERMISSION_GRANTED
                    if (!granted) {
                        pendingMicResult?.success(false)
                        pendingMicResult = result
                        ActivityCompat.requestPermissions(
                            this,
                            arrayOf(Manifest.permission.RECORD_AUDIO),
                            8903
                        )
                    } else {
                        result.success(EcosystemClipboardService.startMicStream())
                    }
                }

                "getContinuityMicStatus" -> {
                    result.success(EcosystemClipboardService.getMicStreamStatusMap())
                }

                "stopContinuityMic" -> {
                    EcosystemClipboardService.stopMicStream()
                    result.success(true)
                }

                "startTvVoiceListening" -> {
                    val sid = call.argument<String>("sessionId") ?: "vs-local"
                    val lang = call.argument<String>("language")
                    val granted = ContextCompat.checkSelfPermission(
                        this,
                        Manifest.permission.RECORD_AUDIO
                    ) == PackageManager.PERMISSION_GRANTED
                    if (!granted) {
                        pendingVoiceResult?.success(false)
                        pendingVoiceResult = result
                        pendingVoiceSessionId = sid
                        pendingVoiceLanguage = lang
                        ActivityCompat.requestPermissions(
                            this,
                            arrayOf(Manifest.permission.RECORD_AUDIO),
                            8904
                        )
                    } else {
                        TvVoiceRecognizer.startListening(this, sid, lang) { ev ->
                            mainHandler.post {
                                platformChannel?.invokeMethod("onVoiceEvent", ev)
                            }
                        }
                        result.success(true)
                    }
                }

                "stopTvVoiceListening" -> {
                    TvVoiceRecognizer.stopListening()
                    result.success(true)
                }

                "transcribePcmForTvVoice" -> {
                    val sid = call.argument<String>("sessionId") ?: "vs-pcm"
                    val pcmB64 = call.argument<String>("pcmB64") ?: ""
                    val sr = call.argument<Int>("sampleRate") ?: 16000
                    val lang = call.argument<String>("language")
                    val pcmBytes = try {
                        Base64.decode(pcmB64, Base64.DEFAULT)
                    } catch (_: Exception) {
                        ByteArray(0)
                    }
                    if (pcmBytes.isEmpty()) {
                        result.success(mapOf("query" to "", "error" to "Empty PCM payload"))
                    } else {
                        TvVoiceRecognizer.transcribePcm(this, sid, pcmBytes, sr, lang) { q, err ->
                            mainHandler.post {
                                result.success(
                                    mapOf(
                                        "sessionId" to sid,
                                        "query" to (q ?: ""),
                                        "error" to err
                                    )
                                )
                            }
                        }
                    }
                }

                "startFindDeviceAlarm" -> {
                    val msg = call.argument<String>("message")
                    EcosystemClipboardService.startFindDeviceAlarm(this, msg)
                    result.success(true)
                }

                "stopFindDeviceAlarm" -> {
                    EcosystemClipboardService.stopFindDeviceAlarm(this)
                    result.success(true)
                }

                "capturePhotoToPc" -> {
                    val mode = call.argument<String>("mode") ?: "photo"
                    val facing = call.argument<String>("facing") ?: "back"
                    val granted = ContextCompat.checkSelfPermission(
                        this,
                        Manifest.permission.CAMERA
                    ) == PackageManager.PERMISSION_GRANTED
                    if (!granted) {
                        ActivityCompat.requestPermissions(
                            this,
                            arrayOf(Manifest.permission.CAMERA),
                            8902
                        )
                        result.success(false)
                    } else {
                        result.success(EcosystemClipboardService.capturePhotoToPc(mode, facing))
                    }
                }

                "isAccessibilityEnabled" -> {
                    result.success(EcosystemAccessibilityService.isEnabled())
                }

                "disableAccessibilityService" -> {
                    result.success(EcosystemAccessibilityService.disableActiveService())
                }

                "getUniversalControlEnabled" -> {
                    result.success(EcosystemClipboardService.isUniversalControlOptIn(this))
                }

                "setUniversalControlEnabled" -> {
                    val enabled = call.argument<Boolean>("enabled") ?: false
                    result.success(EcosystemClipboardService.setUniversalControlOptIn(this, enabled))
                }

                "setActiveRemoteTarget" -> {
                    val target = call.argument<String>("target") ?: "pc"
                    EcosystemClipboardService.setActiveRemoteTarget(this, target)
                    result.success(true)
                }

                "adjustLocalVolume" -> {
                    val direction = call.argument<Int>("direction") ?: 0
                    val am = getSystemService(Context.AUDIO_SERVICE) as AudioManager
                    val adjust = when {
                        direction > 0 -> AudioManager.ADJUST_RAISE
                        direction < 0 -> AudioManager.ADJUST_LOWER
                        Build.VERSION.SDK_INT >= Build.VERSION_CODES.M -> AudioManager.ADJUST_TOGGLE_MUTE
                        else -> AudioManager.ADJUST_MUTE
                    }
                    am.adjustStreamVolume(
                        AudioManager.STREAM_MUSIC,
                        adjust,
                        AudioManager.FLAG_SHOW_UI
                    )
                    val cur = am.getStreamVolume(AudioManager.STREAM_MUSIC)
                    val max = am.getStreamMaxVolume(AudioManager.STREAM_MUSIC).coerceAtLeast(1)
                    val muted = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                        am.isStreamMute(AudioManager.STREAM_MUSIC)
                    } else {
                        cur == 0
                    }
                    result.success(mapOf("volume" to cur.toDouble() / max.toDouble(), "muted" to muted))
                }

                "getLocalVolume" -> {
                    val am = getSystemService(Context.AUDIO_SERVICE) as AudioManager
                    val cur = am.getStreamVolume(AudioManager.STREAM_MUSIC)
                    val max = am.getStreamMaxVolume(AudioManager.STREAM_MUSIC).coerceAtLeast(1)
                    val muted = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                        am.isStreamMute(AudioManager.STREAM_MUSIC)
                    } else {
                        cur == 0
                    }
                    result.success(mapOf("volume" to cur.toDouble() / max.toDouble(), "muted" to muted))
                }

                "updateRemoteMediaSession" -> {
                    val target = call.argument<String>("target") ?: "pc"
                    val player = call.argument<String>("player") ?: ""
                    val status = call.argument<String>("status") ?: "stopped"
                    val title = call.argument<String>("title") ?: ""
                    val artist = call.argument<String>("artist") ?: ""
                    val volume = call.argument<Number>("volume")?.toDouble()
                    val muted = call.argument<Boolean>("muted") ?: false
                    val positionMs = call.argument<Number>("positionMs")?.toLong() ?: 0L
                    EcosystemMediaSessionService.updateFromMediaState(
                        context = this,
                        target = target,
                        player = player,
                        status = status,
                        title = title,
                        artist = artist,
                        volume = volume,
                        muted = muted,
                        positionMs = positionMs
                    )
                    result.success(true)
                }

                "isPhoneStatePermissionGranted" -> {
                    val granted = ContextCompat.checkSelfPermission(
                        this,
                        Manifest.permission.READ_PHONE_STATE
                    ) == PackageManager.PERMISSION_GRANTED
                    result.success(granted)
                }

                "requestPhoneStatePermission" -> {
                    val granted = ContextCompat.checkSelfPermission(
                        this,
                        Manifest.permission.READ_PHONE_STATE
                    ) == PackageManager.PERMISSION_GRANTED
                    if (granted) {
                        result.success(true)
                    } else {
                        pendingPhoneStateResult?.success(false)
                        pendingPhoneStateResult = result
                        ActivityCompat.requestPermissions(
                            this,
                            arrayOf(Manifest.permission.READ_PHONE_STATE),
                            8905
                        )
                    }
                }

                "openAccessibilitySettings" -> {
                    try {
                        startActivity(
                            Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS).apply {
                                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                            }
                        )
                        result.success(true)
                    } catch (_: Exception) {
                        try {
                            startActivity(
                                Intent(Settings.ACTION_SETTINGS).apply {
                                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                                }
                            )
                        } catch (_: Exception) {
                        }
                        result.success(false)
                    }
                }

                "openWebUrl" -> {
                    val url = call.argument<String>("url")?.trim() ?: ""
                    if (!HandoffUrlHelper.isSafeWebUrl(url)) {
                        result.success(false)
                    } else {
                        try {
                            startActivity(
                                Intent(Intent.ACTION_VIEW, Uri.parse(url)).apply {
                                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                                }
                            )
                            result.success(true)
                        } catch (_: Exception) {
                            result.success(false)
                        }
                    }
                }

                "stageStorageFile" -> {
                    val folder = call.argument<String>("folder") ?: ""
                    val relPath = call.argument<String>("relPath") ?: ""
                    val staged = PhoneStorageHelper.stageFileForPull(this, folder, relPath)
                    result.success(staged)
                }

                "isAllFilesAccessGranted" -> {
                    result.success(EcosystemClipboardService.isAllFilesAccessGranted())
                }

                "requestAllFilesAccess" -> {
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                        try {
                            startActivity(
                                Intent(
                                    Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION,
                                    Uri.parse("package:$packageName")
                                ).apply {
                                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                                }
                            )
                        } catch (_: Exception) {
                            try {
                                startActivity(
                                    Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION).apply {
                                        addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                                    }
                                )
                            } catch (_: Exception) {
                            }
                        }
                    }
                    result.success(EcosystemClipboardService.isAllFilesAccessGranted())
                }

                "startPhoneFileShare" -> {
                    result.success(EcosystemClipboardService.startWebDavShare(this))
                }

                "stopPhoneFileShare" -> {
                    result.success(EcosystemClipboardService.stopWebDavShare(this))
                }

                "getPhoneFileShareStatus" -> {
                    result.success(EcosystemClipboardService.getWebDavShareStatusMap(this))
                }

                "consumePendingLaunchAction" -> {
                    val act = pendingLaunchAction
                    pendingLaunchAction = null
                    result.success(act)
                }

                "consumePendingPairHub" -> {
                    val payload = pendingPairHubPayload
                    pendingPairHubPayload = null
                    result.success(payload)
                }

                "getAutomationSettings" -> {
                    result.success(EcosystemClipboardService.getAutomationSettings(this))
                }

                "setTrustedWifiOnly" -> {
                    val enabled = call.argument<Boolean>("enabled") ?: false
                    EcosystemClipboardService.setTrustedWifiOnly(this, enabled)
                    result.success(EcosystemClipboardService.getAutomationSettings(this))
                }

                "addTrustedWifiSsid" -> {
                    val ssid = call.argument<String>("ssid") ?: ""
                    EcosystemClipboardService.addTrustedWifiSsid(this, ssid)
                    result.success(EcosystemClipboardService.getAutomationSettings(this))
                }

                "removeTrustedWifiSsid" -> {
                    val ssid = call.argument<String>("ssid") ?: ""
                    EcosystemClipboardService.removeTrustedWifiSsid(this, ssid)
                    result.success(EcosystemClipboardService.getAutomationSettings(this))
                }

                "setLastActiveTab" -> {
                    val tab = call.argument<Int>("tab") ?: 0
                    EcosystemClipboardService.setLastActiveTab(this, tab)
                    result.success(true)
                }

                "getLastActiveTab" -> {
                    result.success(EcosystemClipboardService.getLastActiveTab(this))
                }

                "getMyDeviceCertificate" -> {
                    val devId = call.argument<String>("deviceId") ?: ""
                    result.success(EcosystemClipboardService.getMyDeviceCertificateJson(this, devId))
                }

                "applyTrustCircleSync" -> {
                    val json = call.argument<String>("payloadJson") ?: ""
                    result.success(EcosystemClipboardService.applyTrustCircleSyncJson(this, json))
                }

                "verifyServerCertificate" -> {
                    val serverId = call.argument<String>("serverDeviceId") ?: ""
                    val serverPub = call.argument<String>("serverPubkey") ?: ""
                    val certJson = call.argument<String>("certJson") ?: ""
                    result.success(
                        EcosystemClipboardService.verifyServerCertificateJson(
                            this,
                            serverId,
                            serverPub,
                            certJson
                        )
                    )
                }

                "isCircleRevoked" -> {
                    val devId = call.argument<String>("deviceId") ?: ""
                    result.success(EcosystemClipboardService.isCircleRevoked(this, devId))
                }

                "sendNativeRemoteMessage" -> {
                    val targetRole = call.argument<String>("targetRole") ?: "pc"
                    val msgJson = call.argument<String>("messageJson") ?: ""
                    val ok = if (msgJson.isNotEmpty()) {
                        EcosystemClipboardService.sendEncryptedMessage(targetRole, msgJson)
                    } else {
                        false
                    }
                    result.success(ok)
                }

                "getNativePeerStatus" -> {
                    result.success(EcosystemClipboardService.getPeerConnectionStatus())
                }

                "ensureNativePeersConnected" -> {
                    EcosystemClipboardService.ensureConnectedNow()
                    result.success(true)
                }

                else -> result.notImplemented()
            }
        }

        handleShareIntent(intent)
        handleLaunchActionIntent(intent)
        handlePairHubIntent(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleShareIntent(intent)
        handleLaunchActionIntent(intent)
        handlePairHubIntent(intent)
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (!hasFocus) return
        if (pendingClipboardSendOnFocus) {
            executePendingClipboardSend()
        } else {
            syncChangedClipboardOnResume()
        }
    }

    private fun computeSha256Hex(text: String): String {
        val digest = java.security.MessageDigest.getInstance("SHA-256")
            .digest(text.toByteArray(Charsets.UTF_8))
        return digest.joinToString("") { "%02x".format(it) }
    }

    private fun syncChangedClipboardOnResume() {
        try {
            val clipboard = getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
            val clip = clipboard.primaryClip ?: return
            if (clip.itemCount == 0) return
            val text = clip.getItemAt(0).coerceToText(this)?.toString().orEmpty()
            if (text.isEmpty() || text.length > 512 * 1024) return
            val hash = computeSha256Hex(text)
            if (hash == lastAutoSyncedClipboardHash ||
                text == EcosystemClipboardService.lastRemoteText ||
                hash == EcosystemClipboardService.lastRemoteHash
            ) {
                lastAutoSyncedClipboardHash = hash
                return
            }
            if (EcosystemClipboardService.pushClipboardTextNow(this, text)) {
                lastAutoSyncedClipboardHash = hash
            }
        } catch (_: Exception) {
        }
    }

    private fun executePendingClipboardSend() {
        if (!pendingClipboardSendOnFocus) return
        pendingClipboardSendOnFocus = false
        try {
            val clipboard = getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
            val clip = clipboard.primaryClip
            val text = if (clip != null && clip.itemCount > 0) {
                clip.getItemAt(0).coerceToText(this)?.toString().orEmpty()
            } else {
                ""
            }
            if (text.isEmpty()) {
                Toast.makeText(this, "Phone clipboard is empty", Toast.LENGTH_SHORT).show()
                return
            }
            val sent = EcosystemClipboardService.pushClipboardTextNow(this, text)
            if (sent) {
                lastAutoSyncedClipboardHash = computeSha256Hex(text)
                Toast.makeText(this, "Sent clipboard to Ecosystem ✓", Toast.LENGTH_SHORT).show()
            } else {
                EcosystemClipboardService.ensureConnected(this)
                Toast.makeText(this, "PC/TV offline — open Ecosystem to pair", Toast.LENGTH_SHORT).show()
            }
        } catch (_: Exception) {
        }
    }

    private fun handleLaunchActionIntent(intent: Intent?) {
        val raw = intent?.getStringExtra(EXTRA_LAUNCH_ACTION)
        val normalized = QuickActionHelpers.normalizeLaunchAction(raw) ?: return
        intent?.removeExtra(EXTRA_LAUNCH_ACTION)
        if (normalized == "send_clipboard") {
            pendingClipboardSendOnFocus = true
            mainHandler.post {
                if (hasWindowFocus()) {
                    executePendingClipboardSend()
                }
            }
            mainHandler.postDelayed({
                if (pendingClipboardSendOnFocus && hasWindowFocus()) {
                    executePendingClipboardSend()
                }
            }, 350L)
            return
        }
        mainHandler.post {
            pendingLaunchAction = normalized
            platformChannel?.invokeMethod("onLaunchAction", normalized)
        }
    }

    private fun handlePairHubIntent(intent: Intent?) {
        val host = intent?.getStringExtra(EXTRA_PAIR_HOST)?.trim().orEmpty()
        if (host.isEmpty()) return
        val port = intent?.getIntExtra(EXTRA_PAIR_PORT, 8900) ?: 8900
        val pin = intent?.getStringExtra(EXTRA_PAIR_PIN)?.trim().orEmpty()
        intent?.removeExtra(EXTRA_PAIR_HOST)
        intent?.removeExtra(EXTRA_PAIR_PORT)
        intent?.removeExtra(EXTRA_PAIR_PIN)
        if (port !in 1..65535) return
        val payload = mapOf<String, Any>(
            "host" to host,
            "port" to port,
            "pin" to pin
        )
        pendingPairHubPayload = payload
        mainHandler.post {
            platformChannel?.invokeMethod("onPairHubIntent", payload)
        }
    }

    override fun onRequestPermissionsResult(
        requestCode: Int,
        permissions: Array<out String>,
        grantResults: IntArray
    ) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode == 8902) {
            val cb = pendingCameraResult
            pendingCameraResult = null
            val granted = grantResults.isNotEmpty() &&
                grantResults[0] == PackageManager.PERMISSION_GRANTED
            if (granted) {
                val ok = EcosystemClipboardService.startCameraStream(
                    pendingCameraFacing,
                    pendingCameraWidth,
                    pendingCameraHeight,
                    pendingCameraFps
                )
                cb?.success(ok)
            } else {
                cb?.success(false)
            }
        } else if (requestCode == 8903) {
            val cb = pendingMicResult
            pendingMicResult = null
            val granted = grantResults.isNotEmpty() &&
                grantResults[0] == PackageManager.PERMISSION_GRANTED
            if (granted) {
                cb?.success(EcosystemClipboardService.startMicStream())
            } else {
                cb?.success(false)
            }
        } else if (requestCode == 8904) {
            val cb = pendingVoiceResult
            val sid = pendingVoiceSessionId
            val lang = pendingVoiceLanguage
            pendingVoiceResult = null
            val granted = grantResults.isNotEmpty() &&
                grantResults[0] == PackageManager.PERMISSION_GRANTED
            if (granted) {
                TvVoiceRecognizer.startListening(this, sid, lang) { ev ->
                    mainHandler.post {
                        platformChannel?.invokeMethod("onVoiceEvent", ev)
                    }
                }
                cb?.success(true)
            } else {
                cb?.success(false)
            }
        } else if (requestCode == 8905) {
            val cb = pendingPhoneStateResult
            pendingPhoneStateResult = null
            val granted = grantResults.isNotEmpty() &&
                grantResults[0] == PackageManager.PERMISSION_GRANTED
            cb?.success(granted)
        } else if (requestCode == 8906) {
            val cb = pendingPostNotifResult
            pendingPostNotifResult = null
            val granted = grantResults.isNotEmpty() &&
                grantResults[0] == PackageManager.PERMISSION_GRANTED
            cb?.success(granted)
        }
    }

    private fun copyUriToCache(uri: Uri): Triple<String, String, Long> {
        val (rawName, _) = queryFileMeta(uri)
        val safeName = rawName.replace(Regex("[^A-Za-z0-9._ -]"), "_")
        val dir = File(cacheDir, "shared_inbox").apply { mkdirs() }
        val dest = File(dir, "${System.currentTimeMillis()}_$safeName")
        contentResolver.openInputStream(uri)?.use { input ->
            FileOutputStream(dest).use { output ->
                input.copyTo(output)
            }
        } ?: throw IllegalStateException("Cannot open selected URI")
        return Triple(dest.absolutePath, safeName, dest.length())
    }

    private fun resolveShareTarget(intent: Intent): String {
        val explicit = intent.getStringExtra("ecosystem_share_target")?.trim() ?: ""
        if (explicit == "pc" || explicit == "tv") return explicit
        val cls = intent.component?.className ?: ""
        return when {
            cls.endsWith("ShareToPcAlias") -> "pc"
            cls.endsWith("ShareToTvAlias") -> "tv"
            else -> ""
        }
    }

    private fun extractLivePhonePositionMsIfNeeded(sharedText: String): Long? {
        val urlMatch = Regex("""https?://[^\s<>"]+""").find(sharedText) ?: return null
        val url = urlMatch.value
        if (!HandoffUrlHelper.isMediaTimestampHost(url)) return null
        HandoffUrlHelper.extractTimestampMs(url)?.let { return it }
        return try {
            val (obj, _) = EcosystemNotificationListener.queryActiveMediaSnapshotJson(this, "phone")
                ?: return null
            val pos = obj.optLong("position_ms", -1L)
            if (pos >= 2000L) pos else null
        } catch (_: Exception) {
            null
        }
    }

    private fun handleShareIntent(intent: Intent?) {
        if (intent == null) return
        val shareTarget = resolveShareTarget(intent)
        val uris = mutableListOf<Uri>()
        when (intent.action) {
            Intent.ACTION_SEND -> {
                @Suppress("DEPRECATION")
                val u = intent.getParcelableExtra<Uri>(Intent.EXTRA_STREAM)
                if (u != null) {
                    uris.add(u)
                } else {
                    val sharedText = intent.getStringExtra(Intent.EXTRA_TEXT)?.trim()
                    if (!sharedText.isNullOrEmpty()) {
                        val subject = intent.getStringExtra(Intent.EXTRA_SUBJECT)?.trim() ?: ""
                        val item = mutableMapOf("text" to sharedText, "title" to subject)
                        if (shareTarget.isNotEmpty()) {
                            item["target"] = shareTarget
                        }
                        extractLivePhonePositionMsIfNeeded(sharedText)?.let { pos ->
                            item["position_ms"] = pos.toString()
                        }
                        mainHandler.post {
                            pendingSharedTexts.add(item)
                            platformChannel?.invokeMethod("onSharedText", item)
                        }
                        return
                    }
                }
            }
            Intent.ACTION_SEND_MULTIPLE -> {
                @Suppress("DEPRECATION")
                val list = intent.getParcelableArrayListExtra<Uri>(Intent.EXTRA_STREAM)
                if (list != null) uris.addAll(list)
            }
            else -> return
        }
        if (uris.isEmpty()) return

        Thread {
            val copied = mutableListOf<String>()
            for (uri in uris) {
                try {
                    val (path, _, _) = copyUriToCache(uri)
                    copied.add(path)
                } catch (_: Exception) {
                }
            }
            if (copied.isNotEmpty()) {
                mainHandler.post {
                    pendingSharedPaths.addAll(copied)
                    if (shareTarget.isNotEmpty()) {
                        pendingSharedFileTarget = shareTarget
                        platformChannel?.invokeMethod(
                            "onSharedFiles",
                            mapOf("paths" to copied, "target" to shareTarget)
                        )
                    } else {
                        platformChannel?.invokeMethod("onSharedFiles", copied)
                    }
                }
            }
        }.start()
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode != REQ_PICK_FILE) return

        val callback = pendingPickResult
        pendingPickResult = null
        if (callback == null) return

        val uri = if (resultCode == Activity.RESULT_OK) data?.data else null
        if (uri == null) {
            callback.success(mapOf("cancelled" to true))
            return
        }

        Thread {
            try {
                val (path, fileName, sizeBytes) = copyUriToCache(uri)
                mainHandler.post {
                    callback.success(
                        mapOf(
                            "cancelled" to false,
                            "path" to path,
                            "filename" to fileName,
                            "size_bytes" to sizeBytes
                        )
                    )
                }
            } catch (e: Exception) {
                mainHandler.post {
                    callback.error("PICK_FAILED", e.message ?: e.toString(), null)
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

    private fun sanitizeDownloadName(raw: String): String {
        val cleaned = raw.replace(Regex("[\\\\/:*?\"<>|]"), "_").trim().trimStart('.')
        return cleaned.ifEmpty { "file.bin" }.take(180)
    }

    private fun saveFileToDownloadsDir(
        sourcePath: String,
        rawFileName: String,
        declaredMime: String?
    ): String? {
        val src = File(sourcePath)
        if (!src.isFile) return null
        val fileName = sanitizeDownloadName(rawFileName)
        val ext = fileName.substringAfterLast('.', "").lowercase()
        val mime = declaredMime?.takeIf { it.isNotBlank() }
            ?: if (ext.isNotEmpty()) MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext) else null
            ?: "application/octet-stream"

        return try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                val values = ContentValues().apply {
                    put(MediaStore.Downloads.DISPLAY_NAME, fileName)
                    put(MediaStore.Downloads.MIME_TYPE, mime)
                    put(MediaStore.Downloads.RELATIVE_PATH, "${Environment.DIRECTORY_DOWNLOADS}/Ecosystem")
                    put(MediaStore.Downloads.IS_PENDING, 1)
                }
                val uri = contentResolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
                    ?: return null
                contentResolver.openOutputStream(uri)?.use { out ->
                    src.inputStream().use { input -> input.copyTo(out) }
                } ?: run {
                    contentResolver.delete(uri, null, null)
                    return null
                }
                val ready = ContentValues().apply { put(MediaStore.Downloads.IS_PENDING, 0) }
                contentResolver.update(uri, ready, null, null)
                "Downloads/Ecosystem/$fileName"
            } else {
                @Suppress("DEPRECATION")
                val dir = File(
                    Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS),
                    "Ecosystem"
                ).apply { mkdirs() }
                var dest = File(dir, fileName)
                if (dest.exists()) {
                    val base = fileName.substringBeforeLast('.', fileName)
                    val dotExt = if (fileName.contains('.')) ".${fileName.substringAfterLast('.')}" else ""
                    var idx = 1
                    while (dest.exists() && idx < 1000) {
                        dest = File(dir, "${base}_$idx$dotExt")
                        idx++
                    }
                }
                src.inputStream().use { input ->
                    FileOutputStream(dest).use { out -> input.copyTo(out) }
                }
                dest.absolutePath
            }
        } catch (_: Exception) {
            null
        }
    }
}
