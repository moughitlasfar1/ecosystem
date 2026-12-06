package com.ecosystem.client

import android.content.Intent
import android.os.Build
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService
import androidx.annotation.RequiresApi

@RequiresApi(Build.VERSION_CODES.N)
class QuickRemoteTileService : TileService() {

    override fun onStartListening() {
        super.onStartListening()
        val online = EcosystemClipboardService.hasAuthenticatedPeer() ||
            MainActivity.platformChannel != null
        qsTile?.apply {
            state = if (online) Tile.STATE_ACTIVE else Tile.STATE_INACTIVE
            label = "Quick Remote"
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                val target = EcosystemClipboardService.getActiveRemoteTarget(applicationContext)
                val targetLabel = if (target == "tv") "Android TV" else "PC Hub"
                subtitle = if (online) targetLabel else "$targetLabel · Offline"
            }
            updateTile()
        }
    }

    override fun onClick() {
        super.onClick()
        EcosystemClipboardService.ensureConnected(this)
        val intent = Intent(this, FloatingRemoteActivity::class.java).apply {
            action = "com.ecosystem.client.TILE_QUICK_REMOTE"
            flags = Intent.FLAG_ACTIVITY_NEW_TASK or
                Intent.FLAG_ACTIVITY_CLEAR_TOP or
                Intent.FLAG_ACTIVITY_EXCLUDE_FROM_RECENTS
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            val pi = MainActivity.createBalSafeActivityPendingIntent(this, 8944, intent)
            startActivityAndCollapse(pi)
        } else {
            @Suppress("DEPRECATION")
            startActivityAndCollapse(intent)
        }
    }
}
