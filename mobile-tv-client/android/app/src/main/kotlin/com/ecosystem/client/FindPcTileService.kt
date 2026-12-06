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
        qsTile?.apply {
            state = Tile.STATE_ACTIVE
            label = "Find My PC"
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                subtitle = "Ring Linux Hub"
            }
            updateTile()
        }
    }

    override fun onClick() {
        super.onClick()
        val sent = EcosystemClipboardService.ringPcFromTile(this)
        qsTile?.apply {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                subtitle = if (sent) "Pinged PC ✓" else "PC offline"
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
