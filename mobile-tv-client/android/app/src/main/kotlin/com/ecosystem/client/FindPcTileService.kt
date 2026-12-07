package com.ecosystem.client

import android.os.Build
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService
import android.widget.Toast
import androidx.annotation.RequiresApi

@RequiresApi(Build.VERSION_CODES.N)
class FindPcTileService : TileService() {

    override fun onStartListening() {
        super.onStartListening()
        val pcLabel = EcosystemClipboardService.connectedPeerLabel("pc")
        val online = pcLabel != null ||
            EcosystemClipboardService.hasAuthenticatedPeer("pc") ||
            MainActivity.platformChannel != null
        qsTile?.apply {
            state = if (online) Tile.STATE_ACTIVE else Tile.STATE_INACTIVE
            label = "Find My PC"
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                subtitle = pcLabel ?: if (online) "Ring Linux Hub" else "PC offline"
            }
            updateTile()
        }
    }

    override fun onClick() {
        super.onClick()
        HapticHelper.click(this)
        val sent = EcosystemClipboardService.ringPcFromTile(this)
        if (!sent) {
            EcosystemClipboardService.ensureConnected(this)
        }
        qsTile?.apply {
            state = if (sent) Tile.STATE_ACTIVE else Tile.STATE_INACTIVE
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                subtitle = if (sent) "Pinged PC ✓" else "Reconnecting…"
            }
            updateTile()
        }
        val msg = if (sent) {
            "Ringing Linux PC ✓"
        } else {
            "PC link offline — open Ecosystem to reconnect"
        }
        Toast.makeText(applicationContext, msg, Toast.LENGTH_SHORT).show()
    }
}
