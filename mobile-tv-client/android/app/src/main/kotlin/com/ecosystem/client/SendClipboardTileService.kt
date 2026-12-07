package com.ecosystem.client

import android.content.Intent
import android.os.Build
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService
import androidx.annotation.RequiresApi

@RequiresApi(Build.VERSION_CODES.N)
class SendClipboardTileService : TileService() {

    override fun onStartListening() {
        super.onStartListening()
        val target = EcosystemClipboardService.getActiveRemoteTarget(applicationContext)
        val peerLabel = EcosystemClipboardService.connectedPeerLabel(target)
            ?: EcosystemClipboardService.connectedPeerLabel("pc")
        val online = peerLabel != null ||
            EcosystemClipboardService.hasAuthenticatedPeer() ||
            MainActivity.platformChannel != null
        qsTile?.apply {
            state = if (online) Tile.STATE_ACTIVE else Tile.STATE_INACTIVE
            label = "Send Clipboard"
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                subtitle = when {
                    peerLabel != null -> "To $peerLabel"
                    online -> "Tap to push"
                    else -> "Offline · Tap to open"
                }
            }
            updateTile()
        }
    }

    override fun onClick() {
        super.onClick()
        HapticHelper.click(this)
        EcosystemClipboardService.ensureConnected(this)
        val intent = Intent(this, MainActivity::class.java).apply {
            action = "com.ecosystem.client.TILE_SEND_CLIPBOARD"
            flags = Intent.FLAG_ACTIVITY_NEW_TASK or
                Intent.FLAG_ACTIVITY_CLEAR_TOP or
                Intent.FLAG_ACTIVITY_SINGLE_TOP
            putExtra(MainActivity.EXTRA_LAUNCH_ACTION, "send_clipboard")
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            val pi = MainActivity.createBalSafeActivityPendingIntent(this, 8941, intent)
            startActivityAndCollapse(pi)
        } else {
            @Suppress("DEPRECATION")
            startActivityAndCollapse(intent)
        }
    }
}
