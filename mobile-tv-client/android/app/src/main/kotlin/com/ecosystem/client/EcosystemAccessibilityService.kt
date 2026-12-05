package com.ecosystem.client

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.GestureDescription
import android.graphics.Path
import android.os.Build
import android.os.Bundle
import android.util.DisplayMetrics
import android.view.WindowManager
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityNodeInfo

/**
 * Pure Wi-Fi Universal Control injector (zero ADB required).
 * Receives normalized `(x, y)` taps, swipes, global navigation actions, and text input
 * over the AEAD-encrypted LAN channel when enabled by the user in Android Accessibility settings.
 */
class EcosystemAccessibilityService : AccessibilityService() {
    companion object {
        @Volatile
        var instance: EcosystemAccessibilityService? = null
            private set

        fun isEnabled(): Boolean = instance != null
    }

    override fun onServiceConnected() {
        super.onServiceConnected()
        instance = this
    }

    override fun onUnbind(intent: android.content.Intent?): Boolean {
        instance = null
        return super.onUnbind(intent)
    }

    override fun onDestroy() {
        instance = null
        super.onDestroy()
    }

    override fun onAccessibilityEvent(event: AccessibilityEvent?) {
        // No passive event scraping; strictly on-demand gesture injection.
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
