package com.ecosystem.client

import android.annotation.SuppressLint
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.view.MotionEvent
import android.view.View
import android.view.Window
import android.widget.Button
import android.widget.FrameLayout
import android.widget.ImageButton
import android.widget.LinearLayout
import android.widget.SeekBar
import android.widget.TextView
import android.widget.Toast
import androidx.core.content.ContextCompat
import kotlin.math.hypot

/**
 * Dialog-themed quick mini-remote overlay opened from `QuickRemoteTileService`.
 * Presents media controls, volume scrubber, TV D-Pad, and TV/PC Mouse touchpad without launching Flutter.
 */
class FloatingRemoteActivity : Activity() {
    companion object {
        private const val KEY_FLOATING_TV_MODE = "floating_remote_tv_mode"
        private const val MOUSE_GAIN = 1.6f
    }

    private var activeTarget: String = "tv"
    private var tvMode: String = "dpad"
    private var lastVolumeSendMs: Long = 0L
    private var lastOfflineToastMs: Long = 0L
    private var isUserSeeking: Boolean = false
    private val mediaListener: () -> Unit = { syncLiveMediaUi() }

    private var gestureStartMs: Long = 0L
    private var gestureTravelPx: Float = 0f
    private var maxPointersSeen: Int = 0
    private var prevX: Float = 0f
    private var prevY: Float = 0f
    private var pendingMoveDx: Float = 0f
    private var pendingMoveDy: Float = 0f
    private var lastMoveFlushMs: Long = 0L
    private var pendingScrollDx: Float = 0f
    private var pendingScrollDy: Float = 0f
    private var lastScrollFlushMs: Long = 0L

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

    private fun flushMouseMove(force: Boolean) {
        val now = System.currentTimeMillis()
        if (!force && now - lastMoveFlushMs < 12L) return
        if (kotlin.math.abs(pendingMoveDx) > 0.05f || kotlin.math.abs(pendingMoveDy) > 0.05f) {
            val dx = pendingMoveDx
            val dy = pendingMoveDy
            pendingMoveDx = 0f
            pendingMoveDy = 0f
            lastMoveFlushMs = now
            val ok = EcosystemClipboardService.sendMouseMove(this, dx, dy, target = activeTarget)
            if (!ok) handleOfflineCommand()
        }
    }

    private fun flushMouseScroll(force: Boolean) {
        val now = System.currentTimeMillis()
        if (!force && now - lastScrollFlushMs < 18L) return
        if (kotlin.math.abs(pendingScrollDx) > 0.01f || kotlin.math.abs(pendingScrollDy) > 0.01f) {
            val dx = pendingScrollDx
            val dy = pendingScrollDy
            pendingScrollDx = 0f
            pendingScrollDy = 0f
            lastScrollFlushMs = now
            val ok = EcosystemClipboardService.sendMouseScroll(this, dx, dy, target = activeTarget)
            if (!ok) handleOfflineCommand()
        }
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

    @SuppressLint("ClickableViewAccessibility")
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        requestWindowFeature(Window.FEATURE_NO_TITLE)
        window?.setBackgroundDrawableResource(android.R.color.transparent)
        setFinishOnTouchOutside(true)
        setContentView(R.layout.activity_floating_remote)
        EcosystemClipboardService.ensureConnected(this)

        val prefs = getSharedPreferences(EcosystemClipboardService.PREFS_NAME, Context.MODE_PRIVATE)
        tvMode = if (prefs.getString(KEY_FLOATING_TV_MODE, "dpad") == "mouse") "mouse" else "dpad"

        val savedTarget = EcosystemClipboardService.getActiveRemoteTarget(this)
        activeTarget = if (savedTarget == "pc" && !EcosystemClipboardService.hasAuthenticatedPeer("tv")) {
            "pc"
        } else if (savedTarget == "tv" || savedTarget == "pc") {
            savedTarget
        } else {
            "tv"
        }

        val targetBtn = findViewById<Button>(R.id.floating_btn_target)
        val modeToggleRow = findViewById<LinearLayout>(R.id.floating_mode_toggle_row)
        val modeDpadBtn = findViewById<Button>(R.id.floating_btn_mode_dpad)
        val modeMouseBtn = findViewById<Button>(R.id.floating_btn_mode_mouse)
        val dpadContainer = findViewById<LinearLayout>(R.id.floating_dpad_container)
        val mouseContainer = findViewById<LinearLayout>(R.id.floating_mouse_container)
        val mouseHideBtn = findViewById<Button>(R.id.floating_btn_mouse_hide)
        val mousePad = findViewById<FrameLayout>(R.id.floating_mouse_pad)

        fun styleToggleButton(btn: Button, selected: Boolean) {
            btn.setBackgroundResource(
                if (selected) R.drawable.widget_btn_teal else R.drawable.widget_btn_bg
            )
            btn.setTextColor(
                ContextCompat.getColor(
                    this,
                    if (selected) R.color.widget_on_accent else R.color.widget_text_primary
                )
            )
        }

        fun refreshTargetUi() {
            targetBtn.text = if (activeTarget == "tv") "TV" else "PC"
            if (activeTarget == "tv") {
                modeToggleRow.visibility = View.VISIBLE
                val isMouse = tvMode == "mouse"
                dpadContainer.visibility = if (isMouse) View.GONE else View.VISIBLE
                mouseContainer.visibility = if (isMouse) View.VISIBLE else View.GONE
                mouseHideBtn.visibility = View.VISIBLE
                styleToggleButton(modeDpadBtn, !isMouse)
                styleToggleButton(modeMouseBtn, isMouse)
            } else {
                modeToggleRow.visibility = View.GONE
                dpadContainer.visibility = View.GONE
                mouseContainer.visibility = View.VISIBLE
                mouseHideBtn.visibility = View.GONE
            }
            EcosystemClipboardService.setActiveRemoteTarget(this, activeTarget)
            syncLiveMediaUi()
        }
        refreshTargetUi()

        targetBtn.setOnClickListener {
            HapticHelper.doubleTick(this)
            activeTarget = if (activeTarget == "tv") "pc" else "tv"
            refreshTargetUi()
        }

        modeDpadBtn.setOnClickListener {
            HapticHelper.tick(this)
            tvMode = "dpad"
            prefs.edit().putString(KEY_FLOATING_TV_MODE, tvMode).apply()
            refreshTargetUi()
        }

        modeMouseBtn.setOnClickListener {
            HapticHelper.tick(this)
            tvMode = "mouse"
            prefs.edit().putString(KEY_FLOATING_TV_MODE, tvMode).apply()
            refreshTargetUi()
        }

        mousePad.setOnTouchListener { _, event ->
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    gestureStartMs = System.currentTimeMillis()
                    gestureTravelPx = 0f
                    maxPointersSeen = 1
                    prevX = event.x
                    prevY = event.y
                    pendingMoveDx = 0f
                    pendingMoveDy = 0f
                    pendingScrollDx = 0f
                    pendingScrollDy = 0f
                    true
                }
                MotionEvent.ACTION_POINTER_DOWN -> {
                    if (event.pointerCount > maxPointersSeen) {
                        maxPointersSeen = event.pointerCount
                    }
                    prevX = event.x
                    prevY = event.y
                    true
                }
                MotionEvent.ACTION_MOVE -> {
                    val count = event.pointerCount
                    if (count > maxPointersSeen) {
                        maxPointersSeen = count
                    }
                    val curX = event.x
                    val curY = event.y
                    val dx = curX - prevX
                    val dy = curY - prevY
                    prevX = curX
                    prevY = curY
                    gestureTravelPx += hypot(dx, dy)
                    if (count >= 2) {
                        pendingScrollDx += dx * 0.08f
                        pendingScrollDy += dy * 0.08f
                        flushMouseScroll(false)
                    } else {
                        pendingMoveDx += dx * MOUSE_GAIN
                        pendingMoveDy += dy * MOUSE_GAIN
                        flushMouseMove(false)
                    }
                    true
                }
                MotionEvent.ACTION_UP -> {
                    flushMouseMove(true)
                    flushMouseScroll(true)
                    val elapsed = System.currentTimeMillis() - gestureStartMs
                    if (gestureTravelPx < 14f && elapsed < 260L) {
                        HapticHelper.click(this)
                        val btn = if (maxPointersSeen >= 2) "right" else "left"
                        val ok = EcosystemClipboardService.sendMouseClick(
                            this,
                            btn,
                            state = "click",
                            target = activeTarget
                        )
                        if (!ok) handleOfflineCommand()
                    }
                    true
                }
                MotionEvent.ACTION_CANCEL -> {
                    pendingMoveDx = 0f
                    pendingMoveDy = 0f
                    pendingScrollDx = 0f
                    pendingScrollDy = 0f
                    true
                }
                else -> false
            }
        }

        findViewById<Button>(R.id.floating_btn_mouse_left).setOnClickListener {
            HapticHelper.click(this)
            val ok = EcosystemClipboardService.sendMouseClick(
                this,
                "left",
                state = "click",
                target = activeTarget
            )
            if (!ok) handleOfflineCommand()
        }
        findViewById<Button>(R.id.floating_btn_mouse_right).setOnClickListener {
            HapticHelper.click(this)
            val ok = EcosystemClipboardService.sendMouseClick(
                this,
                "right",
                state = "click",
                target = activeTarget
            )
            if (!ok) handleOfflineCommand()
        }
        mouseHideBtn.setOnClickListener {
            HapticHelper.tick(this)
            val ok = EcosystemClipboardService.sendMouseHide(this, target = activeTarget)
            if (!ok) handleOfflineCommand()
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
