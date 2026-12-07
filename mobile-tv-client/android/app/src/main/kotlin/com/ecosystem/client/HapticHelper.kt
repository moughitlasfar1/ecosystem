package com.ecosystem.client

import android.content.Context
import android.os.Build
import android.os.VibrationEffect
import android.os.Vibrator
import android.os.VibratorManager

/**
 * Safe tactile haptic helper for Android home widgets, Quick Settings tiles,
 * notification actions, and the Floating Quick Remote overlay.
 */
object HapticHelper {
    @Suppress("DEPRECATION")
    private fun vibrator(context: Context): Vibrator? {
        return try {
            val v = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                val vm = context.getSystemService(Context.VIBRATOR_MANAGER_SERVICE) as? VibratorManager
                vm?.defaultVibrator
            } else {
                context.getSystemService(Context.VIBRATOR_SERVICE) as? Vibrator
            }
            if (v != null && v.hasVibrator()) v else null
        } catch (_: Exception) {
            null
        }
    }

    @Suppress("DEPRECATION")
    private fun playPredefinedOrMs(context: Context, predefinedEffect: Int, fallbackMs: Long) {
        val vib = vibrator(context) ?: return
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                vib.vibrate(VibrationEffect.createPredefined(predefinedEffect))
            } else if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                vib.vibrate(
                    VibrationEffect.createOneShot(fallbackMs, VibrationEffect.DEFAULT_AMPLITUDE)
                )
            } else {
                vib.vibrate(fallbackMs)
            }
        } catch (_: Exception) {
        }
    }

    fun click(context: Context) {
        val eff = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            VibrationEffect.EFFECT_CLICK
        } else {
            0
        }
        playPredefinedOrMs(context, eff, 16L)
    }

    fun tick(context: Context) {
        val eff = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            VibrationEffect.EFFECT_TICK
        } else {
            0
        }
        playPredefinedOrMs(context, eff, 9L)
    }

    fun heavy(context: Context) {
        val eff = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            VibrationEffect.EFFECT_HEAVY_CLICK
        } else {
            0
        }
        playPredefinedOrMs(context, eff, 28L)
    }

    @Suppress("DEPRECATION")
    fun doubleTick(context: Context) {
        val vib = vibrator(context) ?: return
        try {
            val timings = longArrayOf(0L, 12L, 48L, 12L)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                vib.vibrate(VibrationEffect.createWaveform(timings, -1))
            } else {
                vib.vibrate(timings, -1)
            }
        } catch (_: Exception) {
        }
    }
}
