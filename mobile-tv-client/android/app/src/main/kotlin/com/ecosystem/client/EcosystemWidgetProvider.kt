package com.ecosystem.client

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.widget.RemoteViews
import android.widget.Toast

/**
 * Pure-JVM helpers for EcosystemWidgetProvider formatting and target toggling.
 */
object WidgetPolicy {
    fun toggleTarget(current: String): String {
        return if (current.equals("tv", ignoreCase = true)) "pc" else "tv"
    }

    fun formatPlaybackLabel(status: String, title: String, target: String): String {
        val role = if (target.equals("tv", ignoreCase = true)) "TV" else "PC"
        val cleanTitle = title.trim()
        return when {
            status.equals("playing", ignoreCase = true) && cleanTitle.isNotEmpty() ->
                "Playing · $cleanTitle"
            status.equals("playing", ignoreCase = true) ->
                "Playing · $role"
            status.equals("paused", ignoreCase = true) && cleanTitle.isNotEmpty() ->
                "Paused · $cleanTitle"
            status.equals("paused", ignoreCase = true) ->
                "Paused · $role"
            else -> "Idle · $role"
        }
    }

    fun formatVolumeLabel(target: String, volumePct: Int?, muted: Boolean = false): String {
        val role = if (target.equals("tv", ignoreCase = true)) "TV" else "PC"
        if (muted) {
            return if (volumePct != null && volumePct in 0..100) {
                "🔇 $role · ${volumePct}%"
            } else {
                "🔇 $role"
            }
        }
        return if (volumePct != null && volumePct in 0..100) {
            "$role · ${volumePct}%"
        } else {
            "VOL · $role"
        }
    }

    fun formatHeaderTitle(peerLabel: String?): String {
        val clean = peerLabel?.trim().orEmpty()
        return if (clean.isNotEmpty()) "ECOSYSTEM · $clean" else "ECOSYSTEM · Offline"
    }
}

class EcosystemWidgetProvider : AppWidgetProvider() {
    companion object {
        const val ACTION_VOLUME_UP = "com.ecosystem.client.ACTION_WIDGET_VOLUME_UP"
        const val ACTION_VOLUME_DOWN = "com.ecosystem.client.ACTION_WIDGET_VOLUME_DOWN"
        const val ACTION_PLAY_PAUSE = "com.ecosystem.client.ACTION_WIDGET_PLAY_PAUSE"
        const val ACTION_TOGGLE_TARGET = "com.ecosystem.client.ACTION_WIDGET_TOGGLE_TARGET"
        const val ACTION_TOGGLE_MUTE = "com.ecosystem.client.ACTION_WIDGET_TOGGLE_MUTE"

        fun refreshAllWidgets(context: Context) {
            try {
                val mgr = AppWidgetManager.getInstance(context) ?: return
                val ids = mgr.getAppWidgetIds(
                    ComponentName(context, EcosystemWidgetProvider::class.java)
                )
                if (ids.isEmpty()) return
                for (id in ids) {
                    mgr.updateAppWidget(id, buildRemoteViews(context))
                }
            } catch (_: Exception) {
            }
        }

        private fun buildRemoteViews(context: Context): RemoteViews {
            val target = EcosystemClipboardService.getActiveRemoteTarget(context)
            val snap = EcosystemMediaSessionService.snapshotFor(target)
            val status = snap?.status
                ?: if (EcosystemMediaSessionService.currentTarget() == target) {
                    EcosystemMediaSessionService.currentStatus()
                } else {
                    "stopped"
                }
            val title = snap?.title
                ?: if (EcosystemMediaSessionService.currentTarget() == target) {
                    EcosystemMediaSessionService.currentTitle()
                } else {
                    ""
                }
            val player = snap?.player.orEmpty()
            val displayTitle = when {
                title.isNotBlank() && player.isNotBlank() && !title.contains(player, ignoreCase = true) ->
                    "$title · $player"
                title.isNotBlank() -> title
                else -> player
            }
            val volPct = snap?.volumePct
                ?: if (EcosystemMediaSessionService.currentTarget() == target) {
                    EcosystemMediaSessionService.currentVolumePct()
                } else {
                    null
                }
            val muted = snap?.muted ?: false
            val playing = status.equals("playing", ignoreCase = true)
            val peerLabel = EcosystemClipboardService.connectedPeerLabel(target)

            val views = RemoteViews(context.packageName, R.layout.widget_ecosystem)
            views.setTextViewText(
                R.id.widget_header_title,
                WidgetPolicy.formatHeaderTitle(peerLabel)
            )
            views.setTextViewText(
                R.id.widget_btn_target,
                if (target == "tv") "TARGET: TV" else "TARGET: PC"
            )
            views.setTextViewText(
                R.id.widget_playback_status,
                WidgetPolicy.formatPlaybackLabel(status, displayTitle, target)
            )
            views.setImageViewResource(
                R.id.widget_btn_play_pause,
                if (playing) R.drawable.ic_widget_pause else R.drawable.ic_widget_play
            )
            views.setTextViewText(
                R.id.widget_vol_label,
                WidgetPolicy.formatVolumeLabel(target, volPct, muted)
            )

            views.setOnClickPendingIntent(
                R.id.widget_btn_touchpad,
                buildActionIntent(context, "touchpad", 8951)
            )
            views.setOnClickPendingIntent(
                R.id.widget_btn_remote,
                buildActionIntent(context, "remote", 8952)
            )
            views.setOnClickPendingIntent(
                R.id.widget_btn_files,
                buildActionIntent(context, "files", 8953)
            )
            views.setOnClickPendingIntent(
                R.id.widget_btn_vol_down,
                buildBroadcastIntent(context, ACTION_VOLUME_DOWN, 8954)
            )
            views.setOnClickPendingIntent(
                R.id.widget_btn_vol_up,
                buildBroadcastIntent(context, ACTION_VOLUME_UP, 8955)
            )
            views.setOnClickPendingIntent(
                R.id.widget_btn_play_pause,
                buildBroadcastIntent(context, ACTION_PLAY_PAUSE, 8956)
            )
            views.setOnClickPendingIntent(
                R.id.widget_btn_target,
                buildBroadcastIntent(context, ACTION_TOGGLE_TARGET, 8957)
            )
            views.setOnClickPendingIntent(
                R.id.widget_vol_label,
                buildBroadcastIntent(context, ACTION_TOGGLE_MUTE, 8958)
            )
            return views
        }

        private fun buildBroadcastIntent(
            context: Context,
            action: String,
            requestCode: Int
        ): PendingIntent {
            val intent = Intent(context, EcosystemWidgetProvider::class.java).apply {
                this.action = action
            }
            return PendingIntent.getBroadcast(
                context,
                requestCode,
                intent,
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
            )
        }

        private fun buildActionIntent(
            context: Context,
            action: String,
            requestCode: Int
        ): PendingIntent {
            val intent = Intent(context, MainActivity::class.java).apply {
                this.action = "com.ecosystem.client.WIDGET_ACTION_$action"
                flags = Intent.FLAG_ACTIVITY_NEW_TASK or
                    Intent.FLAG_ACTIVITY_CLEAR_TOP or
                    Intent.FLAG_ACTIVITY_SINGLE_TOP
                putExtra(MainActivity.EXTRA_LAUNCH_ACTION, action)
            }
            return MainActivity.createBalSafeActivityPendingIntent(context, requestCode, intent)
        }
    }

    override fun onReceive(context: Context, intent: Intent) {
        super.onReceive(context, intent)
        when (intent.action) {
            ACTION_VOLUME_UP -> {
                HapticHelper.click(context)
                val ok = EcosystemClipboardService.sendMediaControl(context, "volume_up")
                if (!ok) notifyReconnecting(context)
                refreshAllWidgets(context)
            }
            ACTION_VOLUME_DOWN -> {
                HapticHelper.click(context)
                val ok = EcosystemClipboardService.sendMediaControl(context, "volume_down")
                if (!ok) notifyReconnecting(context)
                refreshAllWidgets(context)
            }
            ACTION_PLAY_PAUSE -> {
                HapticHelper.click(context)
                val ok = EcosystemClipboardService.sendMediaControl(context, "play_pause")
                if (!ok) notifyReconnecting(context)
                refreshAllWidgets(context)
            }
            ACTION_TOGGLE_MUTE -> {
                HapticHelper.doubleTick(context)
                val ok = EcosystemClipboardService.sendMediaControl(context, "volume_mute")
                if (!ok) notifyReconnecting(context)
                refreshAllWidgets(context)
            }
            ACTION_TOGGLE_TARGET -> {
                HapticHelper.doubleTick(context)
                val next = WidgetPolicy.toggleTarget(
                    EcosystemClipboardService.getActiveRemoteTarget(context)
                )
                EcosystemClipboardService.setActiveRemoteTarget(context, next)
                refreshAllWidgets(context)
            }
        }
    }

    private fun notifyReconnecting(context: Context) {
        EcosystemClipboardService.ensureConnected(context)
        Toast.makeText(
            context.applicationContext,
            "Reconnecting to Ecosystem — tap again",
            Toast.LENGTH_SHORT
        ).show()
    }

    override fun onUpdate(
        context: Context,
        appWidgetManager: AppWidgetManager,
        appWidgetIds: IntArray
    ) {
        for (appWidgetId in appWidgetIds) {
            appWidgetManager.updateAppWidget(appWidgetId, buildRemoteViews(context))
        }
    }
}
