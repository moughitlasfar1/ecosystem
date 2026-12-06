package com.ecosystem.client

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.GestureDescription
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Intent
import android.graphics.Color
import android.graphics.Path
import android.graphics.PixelFormat
import android.graphics.drawable.GradientDrawable
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.DisplayMetrics
import android.view.Gravity
import android.view.View
import android.view.WindowManager
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityNodeInfo

/**
 * Pure Wi-Fi Universal Control injector + system-wide floating cursor overlay.
 *
 * Security guardrails:
 * - Zero passive event scraping; never logs or transmits window content.
 * - Time-limited active cursor session (15-minute idle auto-timeout).
 * - Persistent notification indicator with one-tap Stop while active.
 * - Auto-disabled immediately when the encrypted peer socket disconnects.
 */
class EcosystemAccessibilityService : AccessibilityService() {
    companion object {
        const val ACTION_STOP_UC_SESSION = "com.ecosystem.client.ACTION_STOP_UC_SESSION"
        private const val UC_CHANNEL_ID = "ecosystem_uc_active"
        private const val UC_NOTIF_ID = 8995
        private const val SESSION_IDLE_TIMEOUT_MS = 15 * 60 * 1000L

        @Volatile
        var instance: EcosystemAccessibilityService? = null
            private set

        fun isEnabled(): Boolean = instance != null

        fun disableActiveService(): Boolean {
            val svc = instance ?: return false
            svc.disableService()
            return true
        }
    }

    private val mainHandler = Handler(Looper.getMainLooper())
    private var cursorView: View? = null
    private var cursorParams: WindowManager.LayoutParams? = null
    private var cursorAttached = false
    private val idleTimeoutRunnable = Runnable { hideCursor() }

    override fun onServiceConnected() {
        super.onServiceConnected()
        instance = this
    }

    override fun onUnbind(intent: android.content.Intent?): Boolean {
        hideCursor()
        instance = null
        return super.onUnbind(intent)
    }

    override fun onDestroy() {
        hideCursor()
        instance = null
        super.onDestroy()
    }

    override fun onAccessibilityEvent(event: AccessibilityEvent?) {
        // Strictly on-demand gesture injection and cursor rendering.
    }

    override fun onInterrupt() {}

    private fun screenSize(): Pair<Float, Float> {
        return try {
            val wm = getSystemService(WINDOW_SERVICE) as WindowManager
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                val b = wm.currentWindowMetrics.bounds
                Pair(b.width().toFloat().coerceAtLeast(1f), b.height().toFloat().coerceAtLeast(1f))
            } else {
                val dm = DisplayMetrics()
                @Suppress("DEPRECATION")
                wm.defaultDisplay.getRealMetrics(dm)
                Pair(dm.widthPixels.toFloat().coerceAtLeast(1f), dm.heightPixels.toFloat().coerceAtLeast(1f))
            }
        } catch (_: Exception) {
            Pair(1080f, 2400f)
        }
    }

    /**
     * Draws or updates a system-wide floating Universal Control cursor above all apps
     * using `TYPE_ACCESSIBILITY_OVERLAY` (requires no extra overlay permission).
     */
    fun updateCursor(active: Boolean, normX: Float, normY: Float) {
        if (!active) {
            hideCursor()
            return
        }
        mainHandler.post {
            try {
                val wm = getSystemService(WINDOW_SERVICE) as WindowManager
                val (w, h) = screenSize()
                val density = resources.displayMetrics.density
                val sizePx = (24 * density).toInt().coerceAtLeast(24)
                val xPx = ((normX.coerceIn(0f, 1f) * w) - sizePx / 2f).toInt()
                val yPx = ((normY.coerceIn(0f, 1f) * h) - sizePx / 2f).toInt()

                if (!cursorAttached || cursorView == null || cursorParams == null) {
                    val dot = View(this).apply {
                        background = GradientDrawable().apply {
                            shape = GradientDrawable.OVAL
                            setColor(Color.argb(225, 166, 59, 31))
                            setStroke((3 * density).toInt().coerceAtLeast(3), Color.WHITE)
                        }
                        elevation = 12f
                    }
                    val overlayType = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.LOLLIPOP_MR1) {
                        WindowManager.LayoutParams.TYPE_ACCESSIBILITY_OVERLAY
                    } else {
                        @Suppress("DEPRECATION")
                        WindowManager.LayoutParams.TYPE_SYSTEM_OVERLAY
                    }
                    val lp = WindowManager.LayoutParams(
                        sizePx,
                        sizePx,
                        overlayType,
                        WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                            WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE or
                            WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN or
                            WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS,
                        PixelFormat.TRANSLUCENT
                    ).apply {
                        gravity = Gravity.TOP or Gravity.START
                        x = xPx
                        y = yPx
                    }
                    wm.addView(dot, lp)
                    cursorView = dot
                    cursorParams = lp
                    cursorAttached = true
                    showActiveSessionNotification()
                } else {
                    val lp = cursorParams!!
                    lp.x = xPx
                    lp.y = yPx
                    wm.updateViewLayout(cursorView, lp)
                }
                mainHandler.removeCallbacks(idleTimeoutRunnable)
                mainHandler.postDelayed(idleTimeoutRunnable, SESSION_IDLE_TIMEOUT_MS)
            } catch (_: Exception) {
            }
        }
    }

    private fun showActiveSessionNotification() {
        try {
            val nm = getSystemService(NotificationManager::class.java)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                val ch = NotificationChannel(
                    UC_CHANNEL_ID,
                    "Universal Control Active",
                    NotificationManager.IMPORTANCE_LOW
                )
                nm.createNotificationChannel(ch)
            }
            val stopIntent = Intent(this, EcosystemClipboardService::class.java).apply {
                action = ACTION_STOP_UC_SESSION
            }
            val stopPending = PendingIntent.getService(
                this,
                8996,
                stopIntent,
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
            )
            val builder = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                Notification.Builder(this, UC_CHANNEL_ID)
            } else {
                @Suppress("DEPRECATION")
                Notification.Builder(this)
            }
            @Suppress("DEPRECATION")
            val notif = builder
                .setContentTitle("Universal Control Active")
                .setContentText("Your PC is controlling this screen — Tap to stop")
                .setSmallIcon(android.R.drawable.ic_menu_mylocation)
                .setOngoing(true)
                .setContentIntent(stopPending)
                .addAction(android.R.drawable.ic_media_pause, "Stop Control", stopPending)
                .build()
            nm.notify(UC_NOTIF_ID, notif)
        } catch (_: Exception) {
        }
    }

    fun disableService() {
        hideCursor()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
            disableSelf()
        }
        instance = null
    }

    fun hideCursor() {
        mainHandler.post {
            mainHandler.removeCallbacks(idleTimeoutRunnable)
            try {
                if (cursorAttached && cursorView != null) {
                    val wm = getSystemService(WINDOW_SERVICE) as WindowManager
                    wm.removeViewImmediate(cursorView)
                }
            } catch (_: Exception) {
            } finally {
                cursorView = null
                cursorParams = null
                cursorAttached = false
            }
            try {
                val nm = getSystemService(NotificationManager::class.java)
                nm.cancel(UC_NOTIF_ID)
            } catch (_: Exception) {
            }
        }
    }

    fun performTap(normX: Float, normY: Float): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.N) return false
        val (w, h) = screenSize()
        val px = (normX.coerceIn(0f, 1f) * w).coerceIn(1f, w - 1f)
        val py = (normY.coerceIn(0f, 1f) * h).coerceIn(1f, h - 1f)
        val path = Path().apply { moveTo(px, py) }
        val stroke = GestureDescription.StrokeDescription(path, 0L, 45L)
        return dispatchGesture(GestureDescription.Builder().addStroke(stroke).build(), null, null)
    }

    fun performSwipe(
        x1: Float,
        y1: Float,
        x2: Float,
        y2: Float,
        durationMs: Long = 220L
    ): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.N) return false
        val (w, h) = screenSize()
        val path = Path().apply {
            moveTo((x1.coerceIn(0f, 1f) * w), (y1.coerceIn(0f, 1f) * h))
            lineTo((x2.coerceIn(0f, 1f) * w), (y2.coerceIn(0f, 1f) * h))
        }
        val stroke = GestureDescription.StrokeDescription(path, 0L, durationMs.coerceIn(50L, 2000L))
        return dispatchGesture(GestureDescription.Builder().addStroke(stroke).build(), null, null)
    }

    fun performKey(key: String): Boolean {
        return when (key) {
            "Back" -> performGlobalAction(GLOBAL_ACTION_BACK)
            "Home" -> performGlobalAction(GLOBAL_ACTION_HOME)
            "Recents" -> performGlobalAction(GLOBAL_ACTION_RECENTS)
            "Notifications" -> performGlobalAction(GLOBAL_ACTION_NOTIFICATIONS)
            else -> false
        }
    }

    fun inputText(text: String): Boolean {
        val root = rootInActiveWindow ?: return false
        val focused = root.findFocus(AccessibilityNodeInfo.FOCUS_INPUT) ?: return false
        val current = focused.text?.toString() ?: ""
        val args = Bundle().apply {
            putCharSequence(
                AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE,
                current + text
            )
        }
        return focused.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, args)
    }
}
