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
import android.widget.Toast

/**
 * Dialog-themed quick mini-remote overlay opened from `QuickRemoteTileService`.
 * Presents media controls, volume scrubber, and TV D-Pad without replacing the underlying app.
 */
class FloatingRemoteActivity : Activity() {
    private var activeTarget: String = "tv"
    private var lastVolumeSendMs: Long = 0L
    private var lastOfflineToastMs: Long = 0L

    private fun dispatchMedia(action: String, volume: Float? = null) {
        val ok = EcosystemClipboardService.sendMediaControl(
            this,
            action,
            volume = volume,
            target = activeTarget
        )
        if (!ok) handleOfflineCommand()
    }

    private fun dispatchKey(key: String) {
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
        }
        refreshTargetUi()

        targetBtn.setOnClickListener {
            activeTarget = if (activeTarget == "tv") "pc" else "tv"
            refreshTargetUi()
        }

        findViewById<ImageButton>(R.id.floating_btn_prev).setOnClickListener {
            dispatchMedia("previous")
        }
        findViewById<ImageButton>(R.id.floating_btn_play_pause).setOnClickListener {
            dispatchMedia("play_pause")
        }
        findViewById<ImageButton>(R.id.floating_btn_next).setOnClickListener {
            dispatchMedia("next")
        }

        findViewById<Button>(R.id.floating_btn_mute).setOnClickListener {
            dispatchMedia("volume_mute")
        }
        findViewById<Button>(R.id.floating_btn_vol_down).setOnClickListener {
            dispatchMedia("volume_down")
        }
        findViewById<Button>(R.id.floating_btn_vol_up).setOnClickListener {
            dispatchMedia("volume_up")
        }

        findViewById<SeekBar>(R.id.floating_seek_volume).setOnSeekBarChangeListener(
            object : SeekBar.OnSeekBarChangeListener {
                override fun onProgressChanged(seekBar: SeekBar?, progress: Int, fromUser: Boolean) {
                    if (!fromUser) return
                    val now = System.currentTimeMillis()
                    if (now - lastVolumeSendMs >= 100L) {
                        lastVolumeSendMs = now
                        dispatchMedia("set_volume", volume = progress / 100f)
                    }
                }

                override fun onStartTrackingTouch(seekBar: SeekBar?) {}

                override fun onStopTrackingTouch(seekBar: SeekBar?) {
                    val p = seekBar?.progress ?: return
                    lastVolumeSendMs = System.currentTimeMillis()
                    dispatchMedia("set_volume", volume = p / 100f)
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
            dispatchKey("DpadCenter")
        }
        findViewById<Button>(R.id.floating_btn_back).setOnClickListener {
            dispatchKey("Back")
        }
        findViewById<Button>(R.id.floating_btn_home).setOnClickListener {
            dispatchKey("Home")
        }

        findViewById<Button>(R.id.floating_btn_open_app).setOnClickListener {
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
            finish()
        }
    }
}
