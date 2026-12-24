package com.ecosystem.client

import android.os.Build
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService
import android.widget.Toast
import androidx.annotation.RequiresApi

/**
 * One-tap Quick Settings Tile to toggle Smart TV mute in the background
 * without opening the Ecosystem app.
 */
@RequiresApi(Build.VERSION_CODES.N)
class TvMuteTileService : TileService() {

    override fun onStartListening() {
        super.onStartListening()
        val online = EcosystemClipboardService.hasAuthenticatedPeer("tv") ||
            EcosystemClipboardService.hasAuthenticatedPeer("pc") ||
            MainActivity.platformChannel != null
        val snap = EcosystemMediaSessionService.snapshotFor("tv")
        val muted = snap?.muted == true
        qsTile?.apply {
            state = when {
                !online -> Tile.STATE_INACTIVE
                muted -> Tile.STATE_ACTIVE
                else -> Tile.STATE_INACTIVE
            }
            label = "TV Mute"
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                subtitle = when {
                    !online -> "TV offline"
                    muted -> "Muted"
                    snap != null -> "${snap.volumePct}% · Tap to mute"
                    else -> "Tap to mute"
                }
            }
            updateTile()
        }
    }

    override fun onClick() {
        super.onClick()
        HapticHelper.click(this)
        val sent = EcosystemClipboardService.sendMediaControl(
            context = this,
            action = "volume_mute",
            target = "tv"
        )
        if (!sent) {
            EcosystemClipboardService.ensureConnected(this)
        }
        val prevMuted = EcosystemMediaSessionService.snapshotFor("tv")?.muted == true
        val optimisticMuted = if (sent) !prevMuted else prevMuted
        qsTile?.apply {
            state = if (sent && optimisticMuted) Tile.STATE_ACTIVE else Tile.STATE_INACTIVE
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                subtitle = when {
                    !sent -> "Reconnecting…"
                    optimisticMuted -> "Muted"
                    else -> "Unmuted"
                }
            }
            updateTile()
        }
        val msg = when {
            !sent -> "TV link offline — reconnecting…"
            optimisticMuted -> "TV muted"
            else -> "TV unmuted"
        }
        Toast.makeText(applicationContext, msg, Toast.LENGTH_SHORT).show()
    }
}
