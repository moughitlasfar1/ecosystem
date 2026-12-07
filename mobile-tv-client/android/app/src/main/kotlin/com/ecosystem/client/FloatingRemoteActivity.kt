package com.ecosystem.client

import android.app.Activity
import android.content.Intent
import android.os.Bundle
import android.view.View
import android.view.Window
import android.widget.Button
import android.widget.ImageButton
import android.widget.LinearLayout
import android.widget.SeekBar
import android.widget.TextView
import android.widget.Toast

/**
 * Dialog-themed quick mini-remote overlay opened from `QuickRemoteTileService`.
 * Presents media controls, volume scrubber, and TV D-Pad without replacing the underlying app.
 */
class FloatingRemoteActivity : Activity() {
    private var activeTarget: String = "tv"
    private var lastVolumeSendMs: Long = 0L
    private var lastOfflineToastMs: Long = 0L
    private var isUserSeeking: Boolean = false
    private val mediaListener: () -> Unit = { syncLiveMediaUi() }

    private fun dispatchMedia(action: String, volume: Float? = null, isTick: Boolean = false) {
        if (isTick) {
            HapticHelper.tick(this)
        } else {
            HapticHelper.click(this)
        }
        val ok = EcosystemClipboardService.sendMediaControl(
            this,
            action,
            volume = volume,
            target = activeTarget
        )
        if (!ok) handleOfflineCommand()
    }

    private fun dispatchKey(key: String, heavy: Boolean = false) {
        if (heavy) {
            HapticHelper.heavy(this)
        } else {
            HapticHelper.click(this)
        }
        val ok = EcosystemClipboardService.sendKeyAction(
            this,
            key,
            target = activeTarget
        )
        if (!ok) handleOfflineCommand()
    }

    private fun handleOfflineCommand() {
        EcosystemClipboardService.ensureConnected(this)
        val now = System.currentTimeMillis()
        if (now - lastOfflineToastMs >= 2000L) {
            lastOfflineToastMs = now
            Toast.makeText(
                this,
                "Reconnecting to Ecosystem — tap again",
                Toast.LENGTH_SHORT
            ).show()
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        requestWindowFeature(Window.FEATURE_NO_TITLE)
        window?.setBackgroundDrawableResource(android.R.color.transparent)
        setFinishOnTouchOutside(true)
        setContentView(R.layout.activity_floating_remote)
        EcosystemClipboardService.ensureConnected(this)

        val savedTarget = EcosystemClipboardService.getActiveRemoteTarget(this)
        activeTarget = if (savedTarget == "pc" && !EcosystemClipboardService.hasAuthenticatedPeer("tv")) {
            "pc"
        } else if (savedTarget == "tv" || savedTarget == "pc") {
            savedTarget
        } else {
            "tv"
        }

        val targetBtn = findViewById<Button>(R.id.floating_btn_target)
        val dpadSection = findViewById<LinearLayout>(R.id.floating_dpad_section)

        fun refreshTargetUi() {
            targetBtn.text = if (activeTarget == "tv") "TV" else "PC"
            dpadSection.visibility = if (activeTarget == "tv") View.VISIBLE else View.GONE
            EcosystemClipboardService.setActiveRemoteTarget(this, activeTarget)
            syncLiveMediaUi()
        }
        refreshTargetUi()

        targetBtn.setOnClickListener {
            HapticHelper.doubleTick(this)
            activeTarget = if (activeTarget == "tv") "pc" else "tv"
            refreshTargetUi()
        }

        findViewById<ImageButton>(R.id.floating_btn_prev).setOnClickListener {
            dispatchMedia("previous")
        }
        findViewById<ImageButton>(R.id.floating_btn_play_pause).setOnClickListener {
            HapticHelper.heavy(this)
            val ok = EcosystemClipboardService.sendMediaControl(
                this,
                "play_pause",
                target = activeTarget
            )
            if (!ok) handleOfflineCommand()
        }
        findViewById<ImageButton>(R.id.floating_btn_next).setOnClickListener {
            dispatchMedia("next")
        }

        findViewById<Button>(R.id.floating_btn_mute).setOnClickListener {
            HapticHelper.doubleTick(this)
            val ok = EcosystemClipboardService.sendMediaControl(
                this,
                "volume_mute",
                target = activeTarget
            )
            if (!ok) handleOfflineCommand()
        }
        findViewById<Button>(R.id.floating_btn_vol_down).setOnClickListener {
            dispatchMedia("volume_down", isTick = true)
        }
        findViewById<Button>(R.id.floating_btn_vol_up).setOnClickListener {
            dispatchMedia("volume_up", isTick = true)
        }

        findViewById<SeekBar>(R.id.floating_seek_volume).setOnSeekBarChangeListener(
            object : SeekBar.OnSeekBarChangeListener {
                override fun onProgressChanged(seekBar: SeekBar?, progress: Int, fromUser: Boolean) {
                    if (!fromUser) return
                    findViewById<TextView>(R.id.floating_vol_pct)?.text = "$progress%"
                    val now = System.currentTimeMillis()
                    if (now - lastVolumeSendMs >= 100L) {
                        lastVolumeSendMs = now
                        dispatchMedia("set_volume", volume = progress / 100f, isTick = true)
                    }
                }

                override fun onStartTrackingTouch(seekBar: SeekBar?) {
                    isUserSeeking = true
                }

                override fun onStopTrackingTouch(seekBar: SeekBar?) {
                    isUserSeeking = false
                    val p = seekBar?.progress ?: return
                    findViewById<TextView>(R.id.floating_vol_pct)?.text = "$p%"
                    lastVolumeSendMs = System.currentTimeMillis()
                    dispatchMedia("set_volume", volume = p / 100f, isTick = false)
                }
            }
        )

        findViewById<Button>(R.id.floating_btn_up).setOnClickListener {
            dispatchKey("DpadUp")
        }
        findViewById<Button>(R.id.floating_btn_down).setOnClickListener {
            dispatchKey("DpadDown")
        }
        findViewById<Button>(R.id.floating_btn_left).setOnClickListener {
            dispatchKey("DpadLeft")
        }
        findViewById<Button>(R.id.floating_btn_right).setOnClickListener {
            dispatchKey("DpadRight")
        }
        findViewById<Button>(R.id.floating_btn_ok).setOnClickListener {
            dispatchKey("DpadCenter", heavy = true)
        }
        findViewById<Button>(R.id.floating_btn_back).setOnClickListener {
            dispatchKey("Back")
        }
        findViewById<Button>(R.id.floating_btn_home).setOnClickListener {
            dispatchKey("Home")
        }

        findViewById<Button>(R.id.floating_btn_open_app).setOnClickListener {
            HapticHelper.click(this)
            val openMain = Intent(this, MainActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_NEW_TASK or
                    Intent.FLAG_ACTIVITY_CLEAR_TOP or
                    Intent.FLAG_ACTIVITY_SINGLE_TOP
                putExtra(
                    MainActivity.EXTRA_LAUNCH_ACTION,
                    if (activeTarget == "tv") "remote" else "touchpad"
                )
            }
            startActivity(openMain)
            finish()
        }
        findViewById<Button>(R.id.floating_btn_close).setOnClickListener {
            HapticHelper.tick(this)
            finish()
        }
    }

    override fun onStart() {
        super.onStart()
        EcosystemMediaSessionService.addListener(mediaListener)
        syncLiveMediaUi()
    }

    override fun onStop() {
        EcosystemMediaSessionService.removeListener(mediaListener)
        super.onStop()
    }

    private fun syncLiveMediaUi() {
        val snap = EcosystemMediaSessionService.snapshotFor(activeTarget)
        val status = snap?.status ?: "stopped"
        val title = snap?.title.orEmpty()
        val player = snap?.player.orEmpty()
        val label = when {
            title.isNotBlank() && player.isNotBlank() && !title.contains(player, ignoreCase = true) ->
                "$title · $player"
            title.isNotBlank() -> title
            else -> player
        }
        val peerOnline = EcosystemClipboardService.connectedPeerLabel(activeTarget)
        val header = if (peerOnline != null) {
            "${WidgetPolicy.formatPlaybackLabel(status, label, activeTarget)} ($peerOnline)"
        } else {
            WidgetPolicy.formatPlaybackLabel(status, label, activeTarget)
        }
        findViewById<TextView>(R.id.floating_now_playing)?.text = header

        val volPct = snap?.volumePct ?: EcosystemMediaSessionService.currentVolumePct()
        val muted = snap?.muted ?: false
        findViewById<TextView>(R.id.floating_vol_pct)?.text =
            if (muted) "Mute" else "$volPct%"
        findViewById<Button>(R.id.floating_btn_mute)?.text =
            if (muted) "Unmute" else "Mute"
        if (!isUserSeeking) {
            findViewById<SeekBar>(R.id.floating_seek_volume)?.progress = volPct.coerceIn(0, 100)
        }
        findViewById<ImageButton>(R.id.floating_btn_play_pause)?.setImageResource(
            if (status.equals("playing", ignoreCase = true)) {
                android.R.drawable.ic_media_pause
            } else {
                android.R.drawable.ic_media_play
            }
        )
    }
}
