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

/**
 * Dialog-themed quick mini-remote overlay opened from `QuickRemoteTileService`.
 * Presents media controls, volume scrubber, and TV D-Pad without replacing the underlying app.
 */
class FloatingRemoteActivity : Activity() {
    private var activeTarget: String = "tv"
    private var lastVolumeSendMs: Long = 0L

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        requestWindowFeature(Window.FEATURE_NO_TITLE)
        setFinishOnTouchOutside(true)
        setContentView(R.layout.activity_floating_remote)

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
            EcosystemClipboardService.sendMediaControl(this, "previous", target = activeTarget)
        }
        findViewById<ImageButton>(R.id.floating_btn_play_pause).setOnClickListener {
            EcosystemClipboardService.sendMediaControl(this, "play_pause", target = activeTarget)
        }
        findViewById<ImageButton>(R.id.floating_btn_next).setOnClickListener {
            EcosystemClipboardService.sendMediaControl(this, "next", target = activeTarget)
        }

        findViewById<Button>(R.id.floating_btn_mute).setOnClickListener {
            EcosystemClipboardService.sendMediaControl(this, "volume_mute", target = activeTarget)
        }
        findViewById<Button>(R.id.floating_btn_vol_down).setOnClickListener {
            EcosystemClipboardService.sendMediaControl(this, "volume_down", target = activeTarget)
        }
        findViewById<Button>(R.id.floating_btn_vol_up).setOnClickListener {
            EcosystemClipboardService.sendMediaControl(this, "volume_up", target = activeTarget)
        }

        findViewById<SeekBar>(R.id.floating_seek_volume).setOnSeekBarChangeListener(
            object : SeekBar.OnSeekBarChangeListener {
                override fun onProgressChanged(seekBar: SeekBar?, progress: Int, fromUser: Boolean) {
                    if (!fromUser) return
                    val now = System.currentTimeMillis()
                    if (now - lastVolumeSendMs >= 100L) {
                        lastVolumeSendMs = now
                        EcosystemClipboardService.sendMediaControl(
                            this@FloatingRemoteActivity,
                            "set_volume",
                            volume = progress / 100f,
                            target = activeTarget
                        )
                    }
                }

                override fun onStartTrackingTouch(seekBar: SeekBar?) {}

                override fun onStopTrackingTouch(seekBar: SeekBar?) {
                    val p = seekBar?.progress ?: return
                    lastVolumeSendMs = System.currentTimeMillis()
                    EcosystemClipboardService.sendMediaControl(
                        this@FloatingRemoteActivity,
                        "set_volume",
                        volume = p / 100f,
                        target = activeTarget
                    )
                }
            }
        )

        findViewById<Button>(R.id.floating_btn_up).setOnClickListener {
            EcosystemClipboardService.sendKeyAction(this, "DpadUp", target = activeTarget)
        }
        findViewById<Button>(R.id.floating_btn_down).setOnClickListener {
            EcosystemClipboardService.sendKeyAction(this, "DpadDown", target = activeTarget)
        }
        findViewById<Button>(R.id.floating_btn_left).setOnClickListener {
            EcosystemClipboardService.sendKeyAction(this, "DpadLeft", target = activeTarget)
        }
        findViewById<Button>(R.id.floating_btn_right).setOnClickListener {
            EcosystemClipboardService.sendKeyAction(this, "DpadRight", target = activeTarget)
        }
        findViewById<Button>(R.id.floating_btn_ok).setOnClickListener {
            EcosystemClipboardService.sendKeyAction(this, "DpadCenter", target = activeTarget)
        }
        findViewById<Button>(R.id.floating_btn_back).setOnClickListener {
            EcosystemClipboardService.sendKeyAction(this, "Back", target = activeTarget)
        }
        findViewById<Button>(R.id.floating_btn_home).setOnClickListener {
            EcosystemClipboardService.sendKeyAction(this, "Home", target = activeTarget)
        }

        findViewById<Button>(R.id.floating_btn_open_app).setOnClickListener {
            val openMain = Intent(this, MainActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP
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
