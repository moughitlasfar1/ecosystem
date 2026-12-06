package com.ecosystem.client

import android.Manifest
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.telephony.TelephonyManager
import androidx.core.content.ContextCompat

/**
 * Pure-JVM phone call state -> remote media auto-pause / restore policy.
 */
object CallAudioPolicy {
    private var pausedOrMutedByCall: Boolean = false
    private var pendingRestoreAction: String? = null

    @Synchronized
    fun reset() {
        pausedOrMutedByCall = false
        pendingRestoreAction = null
    }

    @Synchronized
    fun onCallStateChanged(
        state: String?,
        isRemotePlaying: Boolean,
        hasActivePeer: Boolean
    ): String? {
        return when (state) {
            "RINGING", "OFFHOOK" -> {
                if (pausedOrMutedByCall) return null
                when {
                    isRemotePlaying -> {
                        pausedOrMutedByCall = true
                        pendingRestoreAction = "play"
                        "pause"
                    }
                    hasActivePeer -> {
                        pausedOrMutedByCall = true
                        pendingRestoreAction = "volume_mute"
                        "volume_mute"
                    }
                    else -> null
                }
            }
            "IDLE" -> {
                if (!pausedOrMutedByCall) return null
                val restore = pendingRestoreAction
                pausedOrMutedByCall = false
                pendingRestoreAction = null
                restore
            }
            else -> null
        }
    }
}

/**
 * Listens for phone call state transitions (`READ_PHONE_STATE` permission required at runtime)
 * and automatically pauses/mutes active remote PC/TV media, restoring playback when idle.
 */
class EcosystemCallReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent?) {
        if (intent?.action != TelephonyManager.ACTION_PHONE_STATE_CHANGED) return
        val hasPerm = ContextCompat.checkSelfPermission(
            context,
            Manifest.permission.READ_PHONE_STATE
        ) == PackageManager.PERMISSION_GRANTED
        if (!hasPerm) return

        val rawState = intent.getStringExtra(TelephonyManager.EXTRA_STATE) ?: return
        val normalizedState = when (rawState) {
            TelephonyManager.EXTRA_STATE_RINGING -> "RINGING"
            TelephonyManager.EXTRA_STATE_OFFHOOK -> "OFFHOOK"
            TelephonyManager.EXTRA_STATE_IDLE -> "IDLE"
            else -> return
        }
        val target = if (EcosystemMediaSessionService.isRemotePlaying()) {
            EcosystemMediaSessionService.currentTarget()
        } else {
            EcosystemClipboardService.getActiveRemoteTarget(context)
        }
        val cmd = CallAudioPolicy.onCallStateChanged(
            state = normalizedState,
            isRemotePlaying = EcosystemMediaSessionService.isRemotePlaying(),
            hasActivePeer = EcosystemClipboardService.hasAuthenticatedPeer(target)
        ) ?: return

        EcosystemClipboardService.sendMediaControl(context, cmd, target = target)
    }
}
