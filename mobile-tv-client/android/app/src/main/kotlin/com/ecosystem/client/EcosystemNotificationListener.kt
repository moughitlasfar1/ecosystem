package com.ecosystem.client

import android.app.Notification
import android.app.RemoteInput
import android.app.UiModeManager
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.res.Configuration
import android.media.AudioManager
import android.media.MediaMetadata
import android.media.session.MediaController
import android.media.session.MediaSessionManager
import android.media.session.PlaybackState
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.service.notification.NotificationListenerService
import android.service.notification.StatusBarNotification
import org.json.JSONObject
import java.security.MessageDigest
import java.util.LinkedHashMap
import java.util.concurrent.ConcurrentHashMap

/**
 * Captures posted and dismissed Android notifications, parses inline `RemoteInput`
 * quick-reply actions, and relays them over `EcosystemClipboardService`'s encrypted link.
 *
 * Also executes incoming `notification_action` (`reply` / `dismiss`) requests from PC.
 */
class EcosystemNotificationListener : NotificationListenerService() {
    companion object {
        private const val PREFS = "ecosystem_notif_filter"
        private const val KEY_ALLOWED = "allowed_packages"
        private const val KEY_DENIED = "denied_packages"
        private const val MAX_SEEN_ENTRIES = 200
        private const val SAME_CONTENT_THROTTLE_MS = 1_500L
        private const val SAME_KEY_MIN_INTERVAL_MS = 500L

        private val DEFAULT_BLOCKED_KEYWORDS = listOf(
            "bank", "wallet", "pay", "paypal", "revolut", "wise", "monzo", "chase", "wellsfargo",
            "authenticator", "authy", "1password", "bitwarden", "keepass", "lastpass"
        )

        @Volatile
        private var instance: EcosystemNotificationListener? = null

        private val replyActions = ConcurrentHashMap<String, Pair<Notification.Action, RemoteInput>>()

        fun isPackageAllowed(context: Context, pkg: String): Boolean {
            val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            val allowed = prefs.getStringSet(KEY_ALLOWED, emptySet()) ?: emptySet()
            if (pkg in allowed) return true
            val denied = prefs.getStringSet(KEY_DENIED, emptySet()) ?: emptySet()
            if (pkg in denied) return false
            val lower = pkg.lowercase()
            return DEFAULT_BLOCKED_KEYWORDS.none { lower.contains(it) }
        }

        fun setPackageAllowed(context: Context, pkg: String, allow: Boolean) {
            val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            val allowed = (prefs.getStringSet(KEY_ALLOWED, emptySet()) ?: emptySet()).toMutableSet()
            val denied = (prefs.getStringSet(KEY_DENIED, emptySet()) ?: emptySet()).toMutableSet()
            if (allow) {
                allowed.add(pkg)
                denied.remove(pkg)
            } else {
                denied.add(pkg)
                allowed.remove(pkg)
            }
            prefs.edit()
                .putStringSet(KEY_ALLOWED, allowed)
                .putStringSet(KEY_DENIED, denied)
                .apply()
        }

        fun performRemoteReply(context: Context, notificationId: String, replyText: String): Boolean {
            val pair = replyActions[notificationId] ?: return false
            val (action, remoteInput) = pair
            val pendingIntent = action.actionIntent ?: return false
            return try {
                val fillIntent = Intent()
                val bundle = Bundle().apply {
                    putCharSequence(remoteInput.resultKey, replyText)
                }
                RemoteInput.addResultsToIntent(arrayOf(remoteInput), fillIntent, bundle)
                pendingIntent.send(context, 0, fillIntent)
                true
            } catch (_: Exception) {
                false
            }
        }

        fun dismissNotification(notificationId: String): Boolean {
            replyActions.remove(notificationId)
            val svc = instance ?: return false
            return try {
                svc.cancelNotification(notificationId)
                true
            } catch (_: Exception) {
                false
            }
        }

        fun refreshPhoneMediaSnapshot() {
            val svc = instance ?: return
            svc.publishPhoneMediaSnapshot(force = true)
        }

        fun computeLivePositionMs(pb: PlaybackState?, durationMs: Long?): Long? {
            if (pb == null) return null
            val base = pb.position
            if (base < 0L) return null
            val state = pb.state
            val live = if (
                (state == PlaybackState.STATE_PLAYING ||
                    state == PlaybackState.STATE_FAST_FORWARDING ||
                    state == PlaybackState.STATE_REWINDING) &&
                pb.lastPositionUpdateTime > 0L
            ) {
                val now = SystemClock.elapsedRealtime()
                val elapsed = (now - pb.lastPositionUpdateTime).coerceAtLeast(0L)
                val speed = if (pb.playbackSpeed > 0f) pb.playbackSpeed else 1f
                if (elapsed < 12L * 3600L * 1000L) {
                    base + (elapsed * speed).toLong()
                } else {
                    base
                }
            } else {
                base
            }
            return if (durationMs != null && durationMs > 0L) {
                live.coerceIn(0L, durationMs)
            } else {
                live.coerceAtLeast(0L)
            }
        }

        private fun mapPlaybackStatusStatic(stateCode: Int?): String {
            return when (stateCode) {
                PlaybackState.STATE_PLAYING,
                PlaybackState.STATE_FAST_FORWARDING,
                PlaybackState.STATE_REWINDING,
                PlaybackState.STATE_SKIPPING_TO_NEXT,
                PlaybackState.STATE_SKIPPING_TO_PREVIOUS,
                PlaybackState.STATE_BUFFERING -> "playing"
                PlaybackState.STATE_PAUSED -> "paused"
                else -> "stopped"
            }
        }

        private fun extractResumableUrl(meta: MediaMetadata?, packageName: String): String? {
            if (meta == null) return null
            val uriCandidates = listOf(
                meta.getString(MediaMetadata.METADATA_KEY_MEDIA_URI),
                meta.getString(MediaMetadata.METADATA_KEY_DISPLAY_SUBTITLE),
            )
            for (c in uriCandidates) {
                val trimmed = c?.trim() ?: continue
                if (HandoffUrlHelper.isSafeWebUrl(trimmed)) return trimmed
            }
            val mediaId = meta.getString(MediaMetadata.METADATA_KEY_MEDIA_ID)?.trim()
            if (!mediaId.isNullOrEmpty() &&
                packageName.contains("youtube", ignoreCase = true) &&
                Regex("""^[A-Za-z0-9_-]{11}$""").matches(mediaId)
            ) {
                return "https://www.youtube.com/watch?v=$mediaId"
            }
            return null
        }

        fun queryActiveMediaSnapshotJson(
            context: Context,
            targetRole: String
        ): Pair<JSONObject, String>? {
            return try {
                val mgr = instance?.mediaSessionManager
                    ?: (context.getSystemService(Context.MEDIA_SESSION_SERVICE) as? MediaSessionManager)
                    ?: return null
                val comp = ComponentName(context, EcosystemNotificationListener::class.java)
                val external = mgr.getActiveSessions(comp).filter { it.packageName != context.packageName }
                val primary = external.maxByOrNull { c ->
                    when (mapPlaybackStatusStatic(c.playbackState?.state)) {
                        "playing" -> 3
                        "paused" -> 2
                        else -> 1
                    }
                } ?: return null
                val pb = primary.playbackState
                val status = mapPlaybackStatusStatic(pb?.state)
                val meta = primary.metadata
                val title = (meta?.getString(MediaMetadata.METADATA_KEY_DISPLAY_TITLE)
                    ?: meta?.getString(MediaMetadata.METADATA_KEY_TITLE)
                    ?: "").trim()
                val artist = (meta?.getString(MediaMetadata.METADATA_KEY_ARTIST)
                    ?: meta?.getString(MediaMetadata.METADATA_KEY_ALBUM_ARTIST)
                    ?: meta?.getString(MediaMetadata.METADATA_KEY_DISPLAY_SUBTITLE))
                    ?.trim()?.takeIf { it.isNotEmpty() }
                val album = meta?.getString(MediaMetadata.METADATA_KEY_ALBUM)
                    ?.trim()?.takeIf { it.isNotEmpty() }
                val durationMs = meta?.getLong(MediaMetadata.METADATA_KEY_DURATION)?.takeIf { it > 0L }
                val posMs = computeLivePositionMs(pb, durationMs)
                val resumableUrl = extractResumableUrl(meta, primary.packageName)
                val actions = pb?.actions ?: 0L
                val canNext = actions == 0L || (actions and (PlaybackState.ACTION_SKIP_TO_NEXT or PlaybackState.ACTION_FAST_FORWARD)) != 0L
                val canPrev = actions == 0L || (actions and (PlaybackState.ACTION_SKIP_TO_PREVIOUS or PlaybackState.ACTION_REWIND)) != 0L
                val canSeek = (actions == 0L && durationMs != null && durationMs > 0L) ||
                    (actions and PlaybackState.ACTION_SEEK_TO) != 0L

                val audio = context.getSystemService(Context.AUDIO_SERVICE) as? AudioManager
                val curVol = audio?.getStreamVolume(AudioManager.STREAM_MUSIC) ?: 0
                val maxVol = (audio?.getStreamMaxVolume(AudioManager.STREAM_MUSIC) ?: 1).coerceAtLeast(1)
                val muted = if (audio != null && Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                    audio.isStreamMute(AudioManager.STREAM_MUSIC)
                } else {
                    curVol == 0
                }
                val volScalar = (curVol.toFloat() / maxVol.toFloat()).coerceIn(0f, 1f)
                val player = if (targetRole == "tv") {
                    TvMediaDumpsysParser.friendlyPlayerName(primary.packageName)
                } else {
                    instance?.resolveAppLabel(primary.packageName) ?: primary.packageName
                }

                val json = JSONObject()
                    .put("type", "media_state")
                    .put("device_id", EcosystemClipboardService.currentDeviceId(context))
                    .put("timestamp", System.currentTimeMillis())
                    .put("target", targetRole)
                    .put("player", player)
                    .put("package_name", primary.packageName)
                    .put("status", status)
                    .put("title", title.ifEmpty { player })
                    .put("volume", volScalar.toDouble())
                    .put("muted", muted)
                    .put("can_next", canNext)
                    .put("can_prev", canPrev)
                    .put("can_seek", canSeek)
                if (artist != null) json.put("artist", artist)
                if (album != null) json.put("album", album)
                if (posMs != null) json.put("position_ms", posMs)
                if (durationMs != null) json.put("duration_ms", durationMs)
                if (resumableUrl != null) json.put("url", resumableUrl)

                val signature = "${primary.packageName}|$status|$title|$artist|$volScalar|$muted|$canNext|$canPrev|$canSeek|$durationMs|$resumableUrl"
                json to signature
            } catch (_: SecurityException) {
                null
            } catch (_: Exception) {
                null
            }
        }

        fun dispatchMediaTransportAction(
            context: Context,
            action: String,
            positionMs: Long? = null
        ): Boolean {
            val cleanAction = action.trim().lowercase()
            if (cleanAction !in setOf(
                    "play",
                    "pause",
                    "play_pause",
                    "next",
                    "previous",
                    "stop",
                    "rewind",
                    "fast_forward",
                    "seek"
                )
            ) {
                return false
            }
            return try {
                val mgr = instance?.mediaSessionManager
                    ?: (context.getSystemService(Context.MEDIA_SESSION_SERVICE) as? MediaSessionManager)
                    ?: return false
                val comp = ComponentName(context, EcosystemNotificationListener::class.java)
                val external = mgr.getActiveSessions(comp).filter { it.packageName != context.packageName }
                if (external.isEmpty()) return false
                val primary = external.maxByOrNull { c ->
                    when (c.playbackState?.state) {
                        PlaybackState.STATE_PLAYING,
                        PlaybackState.STATE_BUFFERING,
                        PlaybackState.STATE_FAST_FORWARDING,
                        PlaybackState.STATE_REWINDING -> 3
                        PlaybackState.STATE_PAUSED -> 2
                        else -> 1
                    }
                } ?: return false
                val tc = primary.transportControls
                when (cleanAction) {
                    "play" -> tc.play()
                    "pause" -> tc.pause()
                    "play_pause" -> {
                        val st = primary.playbackState?.state
                        if (st == PlaybackState.STATE_PLAYING || st == PlaybackState.STATE_BUFFERING) {
                            tc.pause()
                        } else {
                            tc.play()
                        }
                    }
                    "next" -> tc.skipToNext()
                    "previous" -> tc.skipToPrevious()
                    "stop" -> tc.stop()
                    "rewind" -> tc.rewind()
                    "fast_forward" -> tc.fastForward()
                    "seek" -> {
                        val target = positionMs ?: return false
                        if (target < 0L) return false
                        val acts = primary.playbackState?.actions ?: 0L
                        if (acts != 0L && (acts and PlaybackState.ACTION_SEEK_TO) == 0L) {
                            return false
                        }
                        tc.seekTo(target)
                    }
                    else -> return false
                }
                true
            } catch (_: SecurityException) {
                false
            } catch (_: Exception) {
                false
            }
        }
    }

    private val mainHandler = Handler(Looper.getMainLooper())
    private var mediaSessionManager: MediaSessionManager? = null
    private var activeSessionsListener: MediaSessionManager.OnActiveSessionsChangedListener? = null
    private val watchedControllers = mutableListOf<Pair<MediaController, MediaController.Callback>>()
    @Volatile
    private var lastPhoneMediaSignature: String? = null
    @Volatile
    private var sessionConnectedAtMs: Long = 0L

    private val seenLock = Any()
    private val seenNotificationKeys = object : LinkedHashMap<String, Long>(256, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, Long>?): Boolean {
            return size > MAX_SEEN_ENTRIES
        }
    }
    private val lastForwardedByKey = object : LinkedHashMap<String, Pair<Long, String>>(256, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, Pair<Long, String>>?): Boolean {
            return size > MAX_SEEN_ENTRIES
        }
    }

    private fun notificationContentHash(title: String, body: String): String {
        val digest = MessageDigest.getInstance("SHA-256")
            .digest("$title\u0000$body".toByteArray(Charsets.UTF_8))
        return digest.joinToString("") { "%02x".format(it) }.take(24)
    }

    private fun extractTitleBody(sbn: StatusBarNotification): Pair<String, String> {
        val extras = sbn.notification.extras
        val title = extras?.getCharSequence(Notification.EXTRA_TITLE)?.toString()?.trim() ?: ""
        val body = extras?.getCharSequence(Notification.EXTRA_TEXT)?.toString()?.trim()
            ?: extras?.getCharSequence(Notification.EXTRA_BIG_TEXT)?.toString()?.trim()
            ?: ""
        return title to body
    }

    private fun seedExistingNotifications() {
        val existing = try {
            activeNotifications
        } catch (_: SecurityException) {
            null
        } catch (_: Exception) {
            null
        } ?: return

        synchronized(seenLock) {
            for (sbn in existing) {
                val (title, body) = extractTitleBody(sbn)
                val hash = notificationContentHash(title, body)
                seenNotificationKeys["${sbn.key}|${sbn.postTime}|$hash"] = sbn.postTime
            }
        }
    }

    private fun isTvUiMode(): Boolean {
        val uiMode = getSystemService(Context.UI_MODE_SERVICE) as? UiModeManager ?: return false
        return uiMode.currentModeType == Configuration.UI_MODE_TYPE_TELEVISION
    }

    override fun onListenerConnected() {
        super.onListenerConnected()
        instance = this
        sessionConnectedAtMs = System.currentTimeMillis()
        seedExistingNotifications()
        startPhoneMediaWatcher()
    }

    override fun onListenerDisconnected() {
        stopPhoneMediaWatcher()
        sessionConnectedAtMs = 0L
        if (instance === this) instance = null
        super.onListenerDisconnected()
    }

    override fun onDestroy() {
        stopPhoneMediaWatcher()
        if (instance === this) instance = null
        super.onDestroy()
    }

    private fun startPhoneMediaWatcher() {
        if (isTvUiMode()) return
        stopPhoneMediaWatcher()
        try {
            val mgr = getSystemService(Context.MEDIA_SESSION_SERVICE) as? MediaSessionManager ?: return
            val comp = ComponentName(this, EcosystemNotificationListener::class.java)
            val listener = MediaSessionManager.OnActiveSessionsChangedListener { controllers ->
                attachControllerCallbacks(controllers ?: emptyList())
                publishPhoneMediaSnapshot(force = false, controllers = controllers)
            }
            mediaSessionManager = mgr
            activeSessionsListener = listener
            mgr.addOnActiveSessionsChangedListener(listener, comp, mainHandler)
            val current = mgr.getActiveSessions(comp)
            attachControllerCallbacks(current)
            publishPhoneMediaSnapshot(force = false, controllers = current)
        } catch (_: SecurityException) {
        } catch (_: Exception) {
        }
    }

    private fun stopPhoneMediaWatcher() {
        clearControllerCallbacks()
        val mgr = mediaSessionManager
        val listener = activeSessionsListener
        if (mgr != null && listener != null) {
            try {
                mgr.removeOnActiveSessionsChangedListener(listener)
            } catch (_: Exception) {
            }
        }
        activeSessionsListener = null
        mediaSessionManager = null
    }

    private fun clearControllerCallbacks() {
        synchronized(watchedControllers) {
            for ((controller, cb) in watchedControllers) {
                try {
                    controller.unregisterCallback(cb)
                } catch (_: Exception) {
                }
            }
            watchedControllers.clear()
        }
    }

    private fun attachControllerCallbacks(controllers: List<MediaController>) {
        clearControllerCallbacks()
        synchronized(watchedControllers) {
            for (controller in controllers) {
                if (controller.packageName == packageName) continue
                val cb = object : MediaController.Callback() {
                    override fun onPlaybackStateChanged(state: PlaybackState?) {
                        publishPhoneMediaSnapshot(force = false)
                    }

                    override fun onMetadataChanged(metadata: MediaMetadata?) {
                        publishPhoneMediaSnapshot(force = false)
                    }

                    override fun onAudioInfoChanged(info: MediaController.PlaybackInfo) {
                        publishPhoneMediaSnapshot(force = false)
                    }

                    override fun onSessionDestroyed() {
                        publishPhoneMediaSnapshot(force = false)
                    }
                }
                try {
                    controller.registerCallback(cb, mainHandler)
                    watchedControllers.add(controller to cb)
                } catch (_: Exception) {
                }
            }
        }
    }

    private fun mapPlaybackStatus(stateCode: Int?): String {
        return when (stateCode) {
            PlaybackState.STATE_PLAYING,
            PlaybackState.STATE_FAST_FORWARDING,
            PlaybackState.STATE_REWINDING,
            PlaybackState.STATE_SKIPPING_TO_NEXT,
            PlaybackState.STATE_SKIPPING_TO_PREVIOUS,
            PlaybackState.STATE_BUFFERING -> "playing"
            PlaybackState.STATE_PAUSED -> "paused"
            else -> "stopped"
        }
    }

    private fun publishPhoneMediaSnapshot(
        force: Boolean,
        controllers: List<MediaController>? = null
    ) {
        if (isTvUiMode()) return
        try {
            val comp = ComponentName(this, EcosystemNotificationListener::class.java)
            val list = controllers
                ?: mediaSessionManager?.getActiveSessions(comp)
                ?: emptyList()
            val external = list.filter { it.packageName != packageName }
            val primary = external.maxByOrNull { c ->
                when (mapPlaybackStatus(c.playbackState?.state)) {
                    "playing" -> 3
                    "paused" -> 2
                    else -> 1
                }
            }

            val audio = getSystemService(Context.AUDIO_SERVICE) as? AudioManager
            val curVol = audio?.getStreamVolume(AudioManager.STREAM_MUSIC) ?: 0
            val maxVol = (audio?.getStreamMaxVolume(AudioManager.STREAM_MUSIC) ?: 1).coerceAtLeast(1)
            val muted = if (audio != null && Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                audio.isStreamMute(AudioManager.STREAM_MUSIC)
            } else {
                curVol == 0
            }
            val volScalar = (curVol.toFloat() / maxVol.toFloat()).coerceIn(0f, 1f)

            val json = JSONObject()
                .put("type", "media_state")
                .put("device_id", EcosystemClipboardService.currentDeviceId(this))
                .put("timestamp", System.currentTimeMillis())
                .put("target", "phone")
                .put("volume", volScalar.toDouble())
                .put("muted", muted)

            val signature: String
            if (primary != null) {
                val pb = primary.playbackState
                val status = mapPlaybackStatus(pb?.state)
                val meta = primary.metadata
                val title = (meta?.getString(MediaMetadata.METADATA_KEY_DISPLAY_TITLE)
                    ?: meta?.getString(MediaMetadata.METADATA_KEY_TITLE)
                    ?: "").trim()
                val artist = (meta?.getString(MediaMetadata.METADATA_KEY_ARTIST)
                    ?: meta?.getString(MediaMetadata.METADATA_KEY_ALBUM_ARTIST)
                    ?: meta?.getString(MediaMetadata.METADATA_KEY_DISPLAY_SUBTITLE))
                    ?.trim()?.takeIf { it.isNotEmpty() }
                val album = meta?.getString(MediaMetadata.METADATA_KEY_ALBUM)
                    ?.trim()?.takeIf { it.isNotEmpty() }
                val player = resolveAppLabel(primary.packageName)
                val actions = pb?.actions ?: 0L
                val canNext = actions == 0L || (actions and (PlaybackState.ACTION_SKIP_TO_NEXT or PlaybackState.ACTION_FAST_FORWARD)) != 0L
                val canPrev = actions == 0L || (actions and (PlaybackState.ACTION_SKIP_TO_PREVIOUS or PlaybackState.ACTION_REWIND)) != 0L
                val durationMs = meta?.getLong(MediaMetadata.METADATA_KEY_DURATION)?.takeIf { it > 0L }
                val posMs = computeLivePositionMs(pb, durationMs)
                val canSeek = (actions == 0L && durationMs != null && durationMs > 0L) ||
                    (actions and PlaybackState.ACTION_SEEK_TO) != 0L
                val resumableUrl = extractResumableUrl(meta, primary.packageName)

                json.put("player", player)
                json.put("package_name", primary.packageName)
                json.put("status", status)
                json.put("title", title.ifEmpty { player })
                if (artist != null) json.put("artist", artist)
                if (album != null) json.put("album", album)
                if (posMs != null) json.put("position_ms", posMs)
                if (durationMs != null) json.put("duration_ms", durationMs)
                if (resumableUrl != null) json.put("url", resumableUrl)
                json.put("can_seek", canSeek)
                json.put("can_next", canNext)
                json.put("can_prev", canPrev)

                val posBucket = (posMs ?: 0L) / 3000L
                signature = "${primary.packageName}|$status|$title|$artist|$volScalar|$muted|$canNext|$canPrev|$canSeek|$durationMs|$posBucket"
            } else {
                json.put("player", "Phone")
                json.put("status", "stopped")
                json.put("title", "")
                json.put("can_next", false)
                json.put("can_prev", false)
                signature = "none|stopped|$volScalar|$muted"
            }

            if (!force && signature == lastPhoneMediaSignature) {
                return
            }
            lastPhoneMediaSignature = signature
            EcosystemClipboardService.sendRawJson(json.toString())
        } catch (_: SecurityException) {
        } catch (_: Exception) {
        }
    }

    override fun onNotificationPosted(sbn: StatusBarNotification?) {
        if (sbn == null) return
        if (sbn.packageName == packageName) return
        if (sbn.isOngoing) return
        if ((sbn.notification.flags and Notification.FLAG_GROUP_SUMMARY) != 0) return
        if (!isPackageAllowed(this, sbn.packageName)) return

        val cutoff = sessionConnectedAtMs
        if (cutoff > 0L && sbn.postTime > 0L && sbn.postTime < cutoff) return

        val (title, body) = extractTitleBody(sbn)
        if (title.isEmpty() && body.isEmpty()) return

        val contentHash = notificationContentHash(title, body)
        val seenKey = "${sbn.key}|${sbn.postTime}|$contentHash"
        val nowMs = System.currentTimeMillis()
        synchronized(seenLock) {
            if (seenNotificationKeys.containsKey(seenKey)) return
            val prev = lastForwardedByKey[sbn.key]
            if (prev != null) {
                val elapsed = nowMs - prev.first
                if (elapsed < SAME_KEY_MIN_INTERVAL_MS) return
                if (prev.second == contentHash && elapsed < SAME_CONTENT_THROTTLE_MS) return
            }
            seenNotificationKeys[seenKey] = nowMs
            lastForwardedByKey[sbn.key] = nowMs to contentHash
        }

        // Inspect actions for inline RemoteInput (Quick Reply)
        var canReply = false
        var replyLabel: String? = null
        val actions = sbn.notification.actions
        if (actions != null) {
            for (action in actions) {
                val inputs = action.remoteInputs
                if (inputs != null && inputs.isNotEmpty() && action.actionIntent != null) {
                    if (replyActions.size > 100) {
                        replyActions.clear()
                    }
                    replyActions[sbn.key] = Pair(action, inputs[0])
                    canReply = true
                    replyLabel = action.title?.toString()?.takeIf { it.isNotBlank() } ?: "Reply"
                    break
                }
            }
        }

        val appName = resolveAppLabel(sbn.packageName)
        val json = JSONObject()
            .put("type", "notification_mirror")
            .put("device_id", EcosystemClipboardService.currentDeviceId(this))
            .put("timestamp", System.currentTimeMillis())
            .put("notification_id", sbn.key)
            .put("package_name", sbn.packageName)
            .put("app_name", appName)
            .put("title", title)
            .put("body", body)
            .put("category", sbn.notification.category ?: "msg")
            .put("dismissed", false)
            .put("can_reply", canReply)
        if (replyLabel != null) {
            json.put("reply_label", replyLabel)
        }

        EcosystemClipboardService.sendRawJson(json.toString())
    }

    override fun onNotificationRemoved(sbn: StatusBarNotification?) {
        if (sbn == null || sbn.packageName == packageName) return
        replyActions.remove(sbn.key)
        synchronized(seenLock) {
            lastForwardedByKey.remove(sbn.key)
        }
        if (!isPackageAllowed(this, sbn.packageName)) return
        val json = JSONObject()
            .put("type", "notification_mirror")
            .put("device_id", EcosystemClipboardService.currentDeviceId(this))
            .put("timestamp", System.currentTimeMillis())
            .put("notification_id", sbn.key)
            .put("package_name", sbn.packageName)
            .put("app_name", resolveAppLabel(sbn.packageName))
            .put("title", "")
            .put("body", "")
            .put("category", sbn.notification.category ?: "msg")
            .put("dismissed", true)
            .toString()

        EcosystemClipboardService.sendRawJson(json)
    }

    private fun resolveAppLabel(pkg: String): String {
        return try {
            val appInfo = packageManager.getApplicationInfo(pkg, 0)
            packageManager.getApplicationLabel(appInfo).toString()
        } catch (_: Exception) {
            pkg
        }
    }
}
