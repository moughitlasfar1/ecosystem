package com.ecosystem.client

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.media.AudioManager
import android.os.Build
import android.os.IBinder
import android.support.v4.media.MediaMetadataCompat
import android.support.v4.media.session.MediaSessionCompat
import android.support.v4.media.session.PlaybackStateCompat
import androidx.core.app.NotificationCompat
import androidx.media.VolumeProviderCompat
import androidx.media.app.NotificationCompat.MediaStyle
import kotlin.math.roundToInt

/**
 * Pure-JVM helpers for MediaSessionCompat + VolumeProviderCompat lifecycle decisions.
 * Separated from Android framework types so unit tests run directly on the JVM.
 */
object MediaSessionPolicy {
    fun volumeFloatToPercent(vol: Double?): Int {
        if (vol == null || vol.isNaN()) return 50
        return (vol.coerceIn(0.0, 1.0) * 100.0).roundToInt().coerceIn(0, 100)
    }

    fun isVolumeOnlyTvPush(target: String, player: String, status: String, title: String): Boolean {
        return target == "tv" &&
            player == "Android TV" &&
            status.equals("stopped", ignoreCase = true) &&
            title.isEmpty()
    }

    fun shouldHoldPlayingState(status: String): Boolean {
        return status.equals("playing", ignoreCase = true)
    }

    fun adjustPercent(current: Int, direction: Int, step: Int = 5): Int {
        return when {
            direction > 0 -> (current + step).coerceIn(0, 100)
            direction < 0 -> (current - step).coerceIn(0, 100)
            else -> current.coerceIn(0, 100)
        }
    }
}

/**
 * Integrates remote PC / Android TV playback into standard Android MediaSessionCompat +
 * VolumeProviderCompat + NotificationCompat.MediaStyle without using Accessibility APIs.
 *
 * Critical Lifecycle Guard: Android only routes hardware volume buttons to `VolumeProviderCompat`
 * while `PlaybackStateCompat` is `STATE_PLAYING` (`mediaSession.isActive = true`). We transition
 * dynamically when remote targets start/pause/stop playback or disconnect.
 */
class EcosystemMediaSessionService : Service() {
    companion object {
        data class MediaTargetSnapshot(
            val target: String,
            val player: String,
            val status: String,
            val title: String,
            val artist: String,
            val volumePct: Int,
            val muted: Boolean,
            val positionMs: Long
        )

        private const val MEDIA_CHANNEL_ID = "ecosystem_media_remote"
        private const val MEDIA_NOTIFICATION_ID = 8940

        private const val ACTION_UPDATE_MEDIA = "com.ecosystem.client.MEDIA_SESSION_UPDATE"
        private const val ACTION_TARGET_DISCONNECTED = "com.ecosystem.client.MEDIA_SESSION_DISCONNECTED"
        private const val ACTION_CMD_PREVIOUS = "com.ecosystem.client.MEDIA_CMD_PREVIOUS"
        private const val ACTION_CMD_PLAY_PAUSE = "com.ecosystem.client.MEDIA_CMD_PLAY_PAUSE"
        private const val ACTION_CMD_NEXT = "com.ecosystem.client.MEDIA_CMD_NEXT"
        private const val ACTION_CMD_STOP = "com.ecosystem.client.MEDIA_CMD_STOP"

        private const val EXTRA_TARGET = "target"
        private const val EXTRA_PLAYER = "player"
        private const val EXTRA_STATUS = "status"
        private const val EXTRA_TITLE = "title"
        private const val EXTRA_ARTIST = "artist"
        private const val EXTRA_VOLUME = "volume"
        private const val EXTRA_HAS_VOLUME = "has_volume"
        private const val EXTRA_MUTED = "muted"
        private const val EXTRA_POSITION_MS = "position_ms"

        private val mainUiHandler = android.os.Handler(android.os.Looper.getMainLooper())
        private val targetSnapshots = java.util.concurrent.ConcurrentHashMap<String, MediaTargetSnapshot>()
        private val stateListeners = java.util.concurrent.CopyOnWriteArraySet<() -> Unit>()

        @Volatile
        private var currentRemotePlaying: Boolean = false

        @Volatile
        private var activeTarget: String = "pc"

        @Volatile
        private var lastStatus: String = "stopped"

        @Volatile
        private var lastPlayer: String = ""

        @Volatile
        private var lastTitle: String = ""

        @Volatile
        private var lastArtist: String = ""

        @Volatile
        private var lastVolumePct: Int = 50

        fun isRemotePlaying(): Boolean = currentRemotePlaying

        fun currentTarget(): String = activeTarget

        fun currentStatus(): String = lastStatus

        fun currentTitle(): String = lastTitle

        fun currentVolumePct(): Int = lastVolumePct

        fun snapshotFor(target: String): MediaTargetSnapshot? {
            val clean = if (target == "tv") "tv" else "pc"
            return targetSnapshots[clean]
        }

        fun addListener(listener: () -> Unit) {
            stateListeners.add(listener)
        }

        fun removeListener(listener: () -> Unit) {
            stateListeners.remove(listener)
        }

        private fun notifyListeners() {
            mainUiHandler.post {
                for (listener in stateListeners) {
                    try {
                        listener()
                    } catch (_: Exception) {
                    }
                }
            }
        }

        fun updateFromMediaState(
            context: Context,
            target: String,
            player: String,
            status: String,
            title: String,
            artist: String,
            volume: Double?,
            muted: Boolean,
            positionMs: Long
        ) {
            val cleanTarget = if (target == "tv") "tv" else "pc"
            val prev = targetSnapshots[cleanTarget]
            val hasVol = volume != null && !volume.isNaN()
            val pct = if (hasVol) MediaSessionPolicy.volumeFloatToPercent(volume) else (prev?.volumePct ?: 50)
            if (MediaSessionPolicy.isVolumeOnlyTvPush(cleanTarget, player, status, title)) {
                targetSnapshots[cleanTarget] = (prev ?: MediaTargetSnapshot(
                    target = cleanTarget,
                    player = "Android TV",
                    status = "stopped",
                    title = "",
                    artist = "",
                    volumePct = pct,
                    muted = muted,
                    positionMs = 0L
                )).copy(volumePct = pct, muted = muted)
            } else {
                targetSnapshots[cleanTarget] = MediaTargetSnapshot(
                    target = cleanTarget,
                    player = player,
                    status = status,
                    title = title,
                    artist = artist,
                    volumePct = pct,
                    muted = muted,
                    positionMs = positionMs
                )
            }
            notifyListeners()

            val intent = Intent(context, EcosystemMediaSessionService::class.java).apply {
                action = ACTION_UPDATE_MEDIA
                putExtra(EXTRA_TARGET, cleanTarget)
                putExtra(EXTRA_PLAYER, player)
                putExtra(EXTRA_STATUS, status)
                putExtra(EXTRA_TITLE, title)
                putExtra(EXTRA_ARTIST, artist)
                putExtra(EXTRA_HAS_VOLUME, hasVol)
                putExtra(EXTRA_VOLUME, volume ?: 0.5)
                putExtra(EXTRA_MUTED, muted)
                putExtra(EXTRA_POSITION_MS, positionMs)
            }
            try {
                context.startService(intent)
            } catch (_: Exception) {
                EcosystemWidgetProvider.refreshAllWidgets(context)
                EcosystemClipboardService.requestQuickTilesRefresh(context)
            }
        }

        fun onTargetDisconnected(context: Context, role: String) {
            val cleanRole = if (role == "tv") "tv" else "pc"
            targetSnapshots.remove(cleanRole)
            notifyListeners()
            if (activeTarget != cleanRole && !currentRemotePlaying) {
                EcosystemWidgetProvider.refreshAllWidgets(context)
                EcosystemClipboardService.requestQuickTilesRefresh(context)
                return
            }
            val intent = Intent(context, EcosystemMediaSessionService::class.java).apply {
                action = ACTION_TARGET_DISCONNECTED
                putExtra(EXTRA_TARGET, cleanRole)
            }
            try {
                context.startService(intent)
            } catch (_: Exception) {
                currentRemotePlaying = false
                lastStatus = "stopped"
                EcosystemWidgetProvider.refreshAllWidgets(context)
                EcosystemClipboardService.requestQuickTilesRefresh(context)
            }
        }
    }

    private lateinit var mediaSession: MediaSessionCompat
    private lateinit var volumeProvider: VolumeProviderCompat
    private var lastPlaybackPositionMs: Long = 0L

    override fun onCreate() {
        super.onCreate()
        ensureChannel()

        volumeProvider = object : VolumeProviderCompat(VOLUME_CONTROL_ABSOLUTE, 100, lastVolumePct) {
            override fun onAdjustVolume(direction: Int) {
                when (direction) {
                    AudioManager.ADJUST_RAISE -> {
                        val next = MediaSessionPolicy.adjustPercent(currentVolume, 1)
                        currentVolume = next
                        lastVolumePct = next
                        EcosystemClipboardService.sendMediaControl(
                            this@EcosystemMediaSessionService,
                            "volume_up",
                            target = activeTarget
                        )
                    }
                    AudioManager.ADJUST_LOWER -> {
                        val next = MediaSessionPolicy.adjustPercent(currentVolume, -1)
                        currentVolume = next
                        lastVolumePct = next
                        EcosystemClipboardService.sendMediaControl(
                            this@EcosystemMediaSessionService,
                            "volume_down",
                            target = activeTarget
                        )
                    }
                }
            }

            override fun onSetVolumeTo(volume: Int) {
                val clamped = volume.coerceIn(0, 100)
                currentVolume = clamped
                lastVolumePct = clamped
                EcosystemClipboardService.sendMediaControl(
                    this@EcosystemMediaSessionService,
                    "set_volume",
                    volume = clamped / 100f,
                    target = activeTarget
                )
            }
        }

        mediaSession = MediaSessionCompat(this, "EcosystemRemoteMediaSession").apply {
            setCallback(object : MediaSessionCompat.Callback() {
                override fun onPlay() {
                    EcosystemClipboardService.sendMediaControl(
                        this@EcosystemMediaSessionService,
                        "play",
                        target = activeTarget
                    )
                }

                override fun onPause() {
                    EcosystemClipboardService.sendMediaControl(
                        this@EcosystemMediaSessionService,
                        "pause",
                        target = activeTarget
                    )
                }

                override fun onSkipToNext() {
                    EcosystemClipboardService.sendMediaControl(
                        this@EcosystemMediaSessionService,
                        "next",
                        target = activeTarget
                    )
                }

                override fun onSkipToPrevious() {
                    EcosystemClipboardService.sendMediaControl(
                        this@EcosystemMediaSessionService,
                        "previous",
                        target = activeTarget
                    )
                }

                override fun onStop() {
                    EcosystemClipboardService.sendMediaControl(
                        this@EcosystemMediaSessionService,
                        "stop",
                        target = activeTarget
                    )
                }
            })
            setPlaybackToRemote(volumeProvider)
            isActive = false
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_CMD_PREVIOUS -> {
                EcosystemClipboardService.sendMediaControl(this, "previous", target = activeTarget)
            }
            ACTION_CMD_PLAY_PAUSE -> {
                EcosystemClipboardService.sendMediaControl(this, "play_pause", target = activeTarget)
            }
            ACTION_CMD_NEXT -> {
                EcosystemClipboardService.sendMediaControl(this, "next", target = activeTarget)
            }
            ACTION_CMD_STOP -> {
                EcosystemClipboardService.sendMediaControl(this, "stop", target = activeTarget)
                deactivateSession()
            }
            ACTION_TARGET_DISCONNECTED -> {
                val target = intent.getStringExtra(EXTRA_TARGET) ?: activeTarget
                if (target == activeTarget) {
                    deactivateSession()
                }
            }
            ACTION_UPDATE_MEDIA -> {
                handleMediaUpdate(intent)
            }
        }
        return START_NOT_STICKY
    }

    private fun handleMediaUpdate(intent: Intent) {
        val target = intent.getStringExtra(EXTRA_TARGET) ?: "pc"
        val player = intent.getStringExtra(EXTRA_PLAYER) ?: ""
        val status = intent.getStringExtra(EXTRA_STATUS) ?: "stopped"
        val title = intent.getStringExtra(EXTRA_TITLE) ?: ""
        val artist = intent.getStringExtra(EXTRA_ARTIST) ?: ""
        val hasVol = intent.getBooleanExtra(EXTRA_HAS_VOLUME, false)
        val vol = intent.getDoubleExtra(EXTRA_VOLUME, 0.5)
        val posMs = intent.getLongExtra(EXTRA_POSITION_MS, 0L)

        activeTarget = target

        if (hasVol) {
            val pct = MediaSessionPolicy.volumeFloatToPercent(vol)
            lastVolumePct = pct
            volumeProvider.currentVolume = pct
        }

        // Preserve active playback & metadata on TV ContentObserver volume-only pushes.
        if (MediaSessionPolicy.isVolumeOnlyTvPush(target, player, status, title)) {
            if (currentRemotePlaying || lastStatus == "paused") {
                postMediaNotification()
            }
            EcosystemWidgetProvider.refreshAllWidgets(this)
            EcosystemClipboardService.requestQuickTilesRefresh(this)
            notifyListeners()
            return
        }

        lastPlayer = player
        lastStatus = status
        lastTitle = title
        lastArtist = artist
        lastPlaybackPositionMs = posMs

        val playing = MediaSessionPolicy.shouldHoldPlayingState(status)
        val paused = status.equals("paused", ignoreCase = true)
        currentRemotePlaying = playing

        if (!playing && !paused) {
            deactivateSession()
            return
        }

        val stateCode = if (playing) {
            PlaybackStateCompat.STATE_PLAYING
        } else {
            PlaybackStateCompat.STATE_PAUSED
        }
        val actions = PlaybackStateCompat.ACTION_PLAY or
            PlaybackStateCompat.ACTION_PAUSE or
            PlaybackStateCompat.ACTION_PLAY_PAUSE or
            PlaybackStateCompat.ACTION_SKIP_TO_NEXT or
            PlaybackStateCompat.ACTION_SKIP_TO_PREVIOUS or
            PlaybackStateCompat.ACTION_STOP

        mediaSession.setMetadata(
            MediaMetadataCompat.Builder()
                .putString(
                    MediaMetadataCompat.METADATA_KEY_TITLE,
                    title.ifBlank { if (target == "tv") "Android TV" else "PC Media" }
                )
                .putString(
                    MediaMetadataCompat.METADATA_KEY_ARTIST,
                    listOfNotNull(
                        artist.takeIf { it.isNotBlank() },
                        player.takeIf { it.isNotBlank() }
                    ).joinToString(" · ").ifBlank { target.uppercase() }
                )
                .build()
        )
        mediaSession.setPlaybackState(
            PlaybackStateCompat.Builder()
                .setActions(actions)
                .setState(stateCode, posMs, if (playing) 1.0f else 0.0f)
                .build()
        )
        mediaSession.isActive = true
        postMediaNotification()
        EcosystemWidgetProvider.refreshAllWidgets(this)
        EcosystemClipboardService.requestQuickTilesRefresh(this)
        notifyListeners()
    }

    private fun deactivateSession() {
        currentRemotePlaying = false
        lastStatus = "stopped"
        mediaSession.setPlaybackState(
            PlaybackStateCompat.Builder()
                .setState(PlaybackStateCompat.STATE_STOPPED, lastPlaybackPositionMs, 0.0f)
                .build()
        )
        mediaSession.isActive = false
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
                stopForeground(STOP_FOREGROUND_REMOVE)
            } else {
                @Suppress("DEPRECATION")
                stopForeground(true)
            }
        } catch (_: Exception) {
        }
        try {
            getSystemService(NotificationManager::class.java)?.cancel(MEDIA_NOTIFICATION_ID)
        } catch (_: Exception) {
        }
        EcosystemWidgetProvider.refreshAllWidgets(this)
        EcosystemClipboardService.requestQuickTilesRefresh(this)
        notifyListeners()
    }

    private fun postMediaNotification() {
        val openIntent = Intent(this, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_NEW_TASK
            putExtra(MainActivity.EXTRA_LAUNCH_ACTION, if (activeTarget == "tv") "remote" else "touchpad")
        }
        val contentPending = PendingIntent.getActivity(
            this,
            8940,
            openIntent,
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        )

        fun cmdPending(action: String, code: Int): PendingIntent {
            val i = Intent(this, EcosystemMediaSessionService::class.java).apply {
                this.action = action
            }
            return PendingIntent.getService(
                this,
                code,
                i,
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
            )
        }

        val playing = currentRemotePlaying
        val subtitle = listOfNotNull(
            lastArtist.takeIf { it.isNotBlank() },
            lastPlayer.takeIf { it.isNotBlank() },
            "${lastVolumePct}%"
        ).joinToString(" · ")

        val notif = NotificationCompat.Builder(this, MEDIA_CHANNEL_ID)
            .setSmallIcon(android.R.drawable.ic_media_play)
            .setContentTitle(lastTitle.ifBlank { "Ecosystem Remote Media" })
            .setContentText(subtitle)
            .setSubText(if (activeTarget == "tv") "Android TV" else "PC Hub")
            .setContentIntent(contentPending)
            .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
            .setOnlyAlertOnce(true)
            .setOngoing(playing)
            .addAction(
                android.R.drawable.ic_media_previous,
                "Previous",
                cmdPending(ACTION_CMD_PREVIOUS, 8941)
            )
            .addAction(
                if (playing) android.R.drawable.ic_media_pause else android.R.drawable.ic_media_play,
                if (playing) "Pause" else "Play",
                cmdPending(ACTION_CMD_PLAY_PAUSE, 8942)
            )
            .addAction(
                android.R.drawable.ic_media_next,
                "Next",
                cmdPending(ACTION_CMD_NEXT, 8943)
            )
            .setStyle(
                MediaStyle()
                    .setMediaSession(mediaSession.sessionToken)
                    .setShowActionsInCompactView(0, 1, 2)
            )
            .build()

        var foregroundStarted = false
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                startForeground(
                    MEDIA_NOTIFICATION_ID,
                    notif,
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK
                )
            } else {
                startForeground(MEDIA_NOTIFICATION_ID, notif)
            }
            foregroundStarted = true
        } catch (_: Exception) {
        }
        if (!foregroundStarted) {
            try {
                getSystemService(NotificationManager::class.java)
                    ?.notify(MEDIA_NOTIFICATION_ID, notif)
            } catch (_: Exception) {
            }
        }
    }

    private fun ensureChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val nm = getSystemService(NotificationManager::class.java)
            val channel = NotificationChannel(
                MEDIA_CHANNEL_ID,
                "Remote Media & Volume Control",
                NotificationManager.IMPORTANCE_LOW
            ).apply {
                lockscreenVisibility = Notification.VISIBILITY_PUBLIC
            }
            nm.createNotificationChannel(channel)
        }
    }

    override fun onDestroy() {
        deactivateSession()
        if (::mediaSession.isInitialized) {
            mediaSession.release()
        }
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null
}
