package com.ecosystem.client

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.GestureDescription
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
 * Receives normalized `(x, y)` cursor moves, taps, swipes, global navigation actions,
 * and text input over the AEAD-encrypted LAN channel without needing ADB.
 */
class EcosystemAccessibilityService : AccessibilityService() {
    companion object {
        @Volatile
        var instance: EcosystemAccessibilityService? = null
            private set

        fun isEnabled(): Boolean = instance != null
    }

    private val mainHandler = Handler(Looper.getMainLooper())
    private var cursorView: View? = null
    private var cursorParams: WindowManager.LayoutParams? = null
    private var cursorAttached = false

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
                } else {
                    val lp = cursorParams!!
                    lp.x = xPx
                    lp.y = yPx
                    wm.updateViewLayout(cursorView, lp)
                }
            } catch (_: Exception) {
            }
        }
    }

    fun hideCursor() {
        mainHandler.post {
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
