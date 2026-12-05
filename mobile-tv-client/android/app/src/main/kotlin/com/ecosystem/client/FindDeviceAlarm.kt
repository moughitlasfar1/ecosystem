package com.ecosystem.client

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.media.AudioAttributes
import android.media.Ringtone
import android.media.RingtoneManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.VibrationEffect
import android.os.Vibrator
import android.os.VibratorManager
import android.util.Log

/**
 * Find My Device alarm controller.
 * Plays an alarm-usage ringtone (audible even in silent/DND mode) + pulsing vibration
 * and posts a high-priority notification with a one-tap Stop button.
 */
object FindDeviceAlarm {
    private const val TAG = "FindDeviceAlarm"
    private const val CHANNEL_ID = "ecosystem_find_device"
    private const val NOTIF_ID = 8990
    const val ACTION_STOP_RING = "com.ecosystem.client.ACTION_STOP_FIND_RING"

    private val handler = Handler(Looper.getMainLooper())
    private var ringtone: Ringtone? = null
    private var vibrator: Vibrator? = null
    private var autoStopRunnable: Runnable? = null

    @Volatile
    var isRinging: Boolean = false
        private set

    @Synchronized
    fun start(context: Context, message: String?) {
        stop(context)
        val appCtx = context.applicationContext
        isRinging = true

        try {
            val uri = RingtoneManager.getDefaultUri(RingtoneManager.TYPE_ALARM)
                ?: RingtoneManager.getDefaultUri(RingtoneManager.TYPE_RINGTONE)
            val rt = RingtoneManager.getRingtone(appCtx, uri)
            if (rt != null) {
                rt.audioAttributes = AudioAttributes.Builder()
                    .setUsage(AudioAttributes.USAGE_ALARM)
                    .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
                    .build()
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                    rt.isLooping = true
                }
                rt.play()
                ringtone = rt
            }
        } catch (e: Exception) {
            Log.e(TAG, "Ringtone error: ${e.message}", e)
        }

        try {
            val vib = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                val vm = appCtx.getSystemService(Context.VIBRATOR_MANAGER_SERVICE) as VibratorManager
                vm.defaultVibrator
            } else {
                @Suppress("DEPRECATION")
                appCtx.getSystemService(Context.VIBRATOR_SERVICE) as Vibrator
            }
            if (vib.hasVibrator()) {
                val pattern = longArrayOf(0, 500, 300, 500, 700)
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                    vib.vibrate(VibrationEffect.createWaveform(pattern, 0))
                } else {
                    @Suppress("DEPRECATION")
                    vib.vibrate(pattern, 0)
                }
                vibrator = vib
            }
        } catch (e: Exception) {
            Log.w(TAG, "Vibrator unavailable: ${e.message}")
        }

        postNotification(appCtx, message ?: "Find My Device alert from PC")

        val stopTask = Runnable { stop(appCtx) }
        autoStopRunnable = stopTask
        handler.postDelayed(stopTask, 45_000L)
    }

    @Synchronized
    fun stop(context: Context? = null) {
        isRinging = false
        autoStopRunnable?.let { handler.removeCallbacks(it) }
        autoStopRunnable = null
        try {
            ringtone?.stop()
        } catch (_: Exception) {
        }
        ringtone = null
        try {
            vibrator?.cancel()
        } catch (_: Exception) {
        }
        vibrator = null
        if (context != null) {
            try {
                val nm = context.applicationContext.getSystemService(NotificationManager::class.java)
                nm.cancel(NOTIF_ID)
            } catch (_: Exception) {
            }
        }
    }

    private fun postNotification(context: Context, body: String) {
        try {
            val nm = context.getSystemService(NotificationManager::class.java)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                val ch = NotificationChannel(
                    CHANNEL_ID,
                    "Find My Device",
                    NotificationManager.IMPORTANCE_HIGH
                )
                nm.createNotificationChannel(ch)
            }
            val stopIntent = Intent(context, EcosystemClipboardService::class.java).apply {
                action = ACTION_STOP_RING
            }
            val stopPending = PendingIntent.getService(
                context,
                8991,
                stopIntent,
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
            )
            val builder = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                Notification.Builder(context, CHANNEL_ID)
            } else {
                @Suppress("DEPRECATION")
                Notification.Builder(context)
            }
            @Suppress("DEPRECATION")
            val notif = builder
                .setContentTitle("Find My Device")
                .setContentText("$body — Tap to silence")
                .setSmallIcon(android.R.drawable.ic_lock_idle_alarm)
                .setOngoing(true)
                .setContentIntent(stopPending)
                .addAction(android.R.drawable.ic_media_pause, "Stop Ringing", stopPending)
                .build()
            nm.notify(NOTIF_ID, notif)
        } catch (_: Exception) {
        }
    }
}
