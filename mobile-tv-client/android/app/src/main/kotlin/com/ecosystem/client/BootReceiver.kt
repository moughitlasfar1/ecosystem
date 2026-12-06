package com.ecosystem.client

import android.app.UiModeManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.os.Build
import android.os.UserManager

/**
 * Starts `EcosystemClipboardService` (and therefore `LocalPeerServer` on Android TV)
 * automatically on device boot in foreground `connectedDevice` mode.
 */
class BootReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent?) {
        val action = intent?.action ?: return
        if (action != Intent.ACTION_BOOT_COMPLETED &&
            action != Intent.ACTION_LOCKED_BOOT_COMPLETED &&
            action != "android.intent.action.QUICKBOOT_POWERON"
        ) {
            return
        }

        // Wait until Credential Encrypted Storage is unlocked if running Direct Boot.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
            val um = context.getSystemService(Context.USER_SERVICE) as? UserManager
            if (um != null && !um.isUserUnlocked) {
                return
            }
        }

        val uiMode = context.getSystemService(Context.UI_MODE_SERVICE) as? UiModeManager
        val isTv = uiMode?.currentModeType == Configuration.UI_MODE_TYPE_TELEVISION ||
            context.packageManager.hasSystemFeature(PackageManager.FEATURE_LEANBACK)
        val hasSavedPeers = try {
            EcosystemClipboardService.getSavedPeer(context, "pc") != null ||
                EcosystemClipboardService.getSavedPeer(context, "tv") != null
        } catch (_: Exception) {
            false
        }
        if (!isTv && !hasSavedPeers) {
            return
        }

        val svcIntent = Intent(context, EcosystemClipboardService::class.java).apply {
            putExtra(EcosystemClipboardService.EXTRA_BOOT_START, true)
        }
        EcosystemClipboardService.bootLaunchInProgress = true
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                context.startForegroundService(svcIntent)
            } else {
                context.startService(svcIntent)
            }
        } catch (_: Exception) {
            EcosystemClipboardService.bootLaunchInProgress = false
        }
    }
}
