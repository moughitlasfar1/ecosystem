package com.ecosystem.client

object QuickActionHelpers {
    private val VALID_ACTIONS = setOf("touchpad", "remote", "files", "send_clipboard", "tv_voice_search")

    fun escapeJson(value: String): String {
        val sb = StringBuilder(value.length + 8)
        for (ch in value) {
            when (ch) {
                '\\' -> sb.append("\\\\")
                '"' -> sb.append("\\\"")
                '\n' -> sb.append("\\n")
                '\r' -> sb.append("\\r")
                '\t' -> sb.append("\\t")
                else -> {
                    if (ch.code < 0x20) {
                        sb.append(String.format("\\u%04x", ch.code))
                    } else {
                        sb.append(ch)
                    }
                }
            }
        }
        return sb.toString()
    }

    fun buildFindPcPayload(deviceId: String, timestampMs: Long, message: String): String {
        return "{\"type\":\"find_device\",\"device_id\":\"${escapeJson(deviceId)}\"," +
            "\"timestamp\":$timestampMs,\"action\":\"ring\",\"target\":\"pc\"," +
            "\"message\":\"${escapeJson(message)}\"}"
    }

    fun buildClipboardPayload(
        deviceId: String,
        timestampMs: Long,
        text: String,
        sha256Hex: String,
        mimeType: String = "text/plain"
    ): String {
        return "{\"type\":\"clipboard_sync\",\"device_id\":\"${escapeJson(deviceId)}\"," +
            "\"timestamp\":$timestampMs,\"mime_type\":\"${escapeJson(mimeType)}\"," +
            "\"payload\":\"${escapeJson(text)}\",\"content_hash\":\"${escapeJson(sha256Hex)}\"}"
    }

    fun buildMediaControlPayload(
        deviceId: String,
        timestampMs: Long,
        action: String,
        volume: Float? = null,
        target: String? = null
    ): String {
        val sb = StringBuilder()
        sb.append("{\"type\":\"media_control\",\"device_id\":\"").append(escapeJson(deviceId)).append('"')
        sb.append(",\"timestamp\":").append(timestampMs)
        sb.append(",\"action\":\"").append(escapeJson(action)).append('"')
        if (volume != null && !volume.isNaN()) {
            val clamped = volume.coerceIn(0f, 1f)
            sb.append(",\"volume\":").append(String.format(java.util.Locale.US, "%.4f", clamped))
        }
        if (!target.isNullOrBlank()) {
            sb.append(",\"target\":\"").append(escapeJson(target)).append('"')
        }
        sb.append('}')
        return sb.toString()
    }

    fun buildKeyActionPayload(
        deviceId: String,
        timestampMs: Long,
        key: String,
        longPress: Boolean = false,
        target: String? = "tv"
    ): String {
        val sb = StringBuilder()
        sb.append("{\"type\":\"key_action\",\"device_id\":\"").append(escapeJson(deviceId)).append('"')
        sb.append(",\"timestamp\":").append(timestampMs)
        sb.append(",\"key\":\"").append(escapeJson(key)).append('"')
        if (longPress) {
            sb.append(",\"long_press\":true")
        }
        if (!target.isNullOrBlank()) {
            sb.append(",\"target\":\"").append(escapeJson(target)).append('"')
        }
        sb.append('}')
        return sb.toString()
    }

    fun buildTvVolumeMediaStatePayload(
        deviceId: String,
        timestampMs: Long,
        volume: Float,
        muted: Boolean
    ): String {
        val clamped = volume.coerceIn(0f, 1f)
        return "{\"type\":\"media_state\",\"device_id\":\"${escapeJson(deviceId)}\"," +
            "\"timestamp\":$timestampMs,\"player\":\"Android TV\",\"status\":\"stopped\"," +
            "\"title\":\"\",\"volume\":${String.format(java.util.Locale.US, "%.4f", clamped)}," +
            "\"muted\":$muted,\"target\":\"tv\",\"can_next\":false,\"can_prev\":false}"
    }

    fun buildMouseMovePayload(
        deviceId: String,
        timestampMs: Long,
        dx: Float,
        dy: Float,
        target: String? = null
    ): String? {
        if (!dx.isFinite() || !dy.isFinite()) return null
        val cx = dx.coerceIn(-2000f, 2000f)
        val cy = dy.coerceIn(-2000f, 2000f)
        val sb = StringBuilder()
        sb.append("{\"type\":\"mouse_move\",\"device_id\":\"").append(escapeJson(deviceId)).append('"')
        sb.append(",\"timestamp\":").append(timestampMs)
        sb.append(",\"dx\":").append(String.format(java.util.Locale.US, "%.2f", cx))
        sb.append(",\"dy\":").append(String.format(java.util.Locale.US, "%.2f", cy))
        if (!target.isNullOrBlank()) {
            sb.append(",\"target\":\"").append(escapeJson(target)).append('"')
        }
        sb.append('}')
        return sb.toString()
    }

    fun buildMouseClickPayload(
        deviceId: String,
        timestampMs: Long,
        button: String,
        state: String = "click",
        target: String? = null
    ): String? {
        val cleanBtn = when (button.trim().lowercase()) {
            "left" -> "left"
            "right" -> "right"
            "middle" -> "middle"
            else -> return null
        }
        val cleanState = when (state.trim().lowercase()) {
            "click" -> "click"
            "down" -> "down"
            "up" -> "up"
            else -> return null
        }
        val sb = StringBuilder()
        sb.append("{\"type\":\"mouse_click\",\"device_id\":\"").append(escapeJson(deviceId)).append('"')
        sb.append(",\"timestamp\":").append(timestampMs)
        sb.append(",\"button\":\"").append(cleanBtn).append('"')
        sb.append(",\"state\":\"").append(cleanState).append('"')
        if (!target.isNullOrBlank()) {
            sb.append(",\"target\":\"").append(escapeJson(target)).append('"')
        }
        sb.append('}')
        return sb.toString()
    }

    fun buildMouseScrollPayload(
        deviceId: String,
        timestampMs: Long,
        dx: Float,
        dy: Float,
        target: String? = null
    ): String? {
        if (!dx.isFinite() || !dy.isFinite()) return null
        val cx = dx.coerceIn(-500f, 500f)
        val cy = dy.coerceIn(-500f, 500f)
        val sb = StringBuilder()
        sb.append("{\"type\":\"mouse_scroll\",\"device_id\":\"").append(escapeJson(deviceId)).append('"')
        sb.append(",\"timestamp\":").append(timestampMs)
        sb.append(",\"dx\":").append(String.format(java.util.Locale.US, "%.2f", cx))
        sb.append(",\"dy\":").append(String.format(java.util.Locale.US, "%.2f", cy))
        if (!target.isNullOrBlank()) {
            sb.append(",\"target\":\"").append(escapeJson(target)).append('"')
        }
        sb.append('}')
        return sb.toString()
    }

    fun buildMouseHidePayload(
        deviceId: String,
        timestampMs: Long,
        target: String = "tv"
    ): String {
        val cleanTarget = if (target == "pc") "pc" else "tv"
        return "{\"type\":\"remote_pointer\",\"device_id\":\"${escapeJson(deviceId)}\"," +
            "\"timestamp\":$timestampMs,\"action\":\"mouse_hide\",\"target\":\"$cleanTarget\"}"
    }

    fun normalizeLaunchAction(raw: String?): String? {
        val cleaned = raw?.trim()?.lowercase() ?: return null
        return if (cleaned in VALID_ACTIONS) cleaned else null
    }

    fun mapMediaControlActionToKeyCode(action: String): Int? {
        return when (action.trim().lowercase()) {
            "play_pause" -> 85   // KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE
            "play" -> 126        // KeyEvent.KEYCODE_MEDIA_PLAY
            "pause" -> 127       // KeyEvent.KEYCODE_MEDIA_PAUSE
            "next" -> 87         // KeyEvent.KEYCODE_MEDIA_NEXT
            "previous" -> 88     // KeyEvent.KEYCODE_MEDIA_PREVIOUS
            "stop" -> 86         // KeyEvent.KEYCODE_MEDIA_STOP
            "rewind" -> 89       // KeyEvent.KEYCODE_MEDIA_REWIND
            "fast_forward" -> 90 // KeyEvent.KEYCODE_MEDIA_FAST_FORWARD
            else -> null
        }
    }

    private val ANDROID_KEYCODE_MAP = mapOf(
        "DpadUp" to 19,
        "UpArrow" to 19,
        "DpadDown" to 20,
        "DownArrow" to 20,
        "DpadLeft" to 21,
        "LeftArrow" to 21,
        "DpadRight" to 22,
        "RightArrow" to 22,
        "DpadCenter" to 23,
        "Select" to 23,
        "Return" to 66,
        "Enter" to 66,
        "Back" to 4,
        "Escape" to 111,
        "Home" to 3,
        "Recents" to 187,
        "AppSwitch" to 187,
        "Menu" to 82,
        "Settings" to 176,
        "Search" to 84,
        "Voice" to 231,
        "VoiceAssist" to 231,
        "Assistant" to 219,
        "VolumeUp" to 24,
        "VolumeDown" to 25,
        "VolumeMute" to 164,
        "Mute" to 164,
        "ChannelUp" to 166,
        "ChannelDown" to 167,
        "MediaPlayPause" to 85,
        "MediaPlay" to 126,
        "MediaPause" to 127,
        "MediaStop" to 86,
        "MediaRewind" to 89,
        "MediaFastForward" to 90,
        "MediaNext" to 87,
        "MediaPrev" to 88,
        "MediaPrevious" to 88,
        "Info" to 165,
        "Captions" to 175,
        "Guide" to 172,
        "TvInput" to 178,
        "Power" to 26,
        "WakeUp" to 224,
        "Sleep" to 223,
        "Backspace" to 67,
        "Delete" to 67,
        "ForwardDelete" to 112,
        "Space" to 62,
        "Tab" to 61,
        "PageUp" to 92,
        "PageDown" to 93,
        "Num0" to 7,
        "0" to 7,
        "Num1" to 8,
        "1" to 8,
        "Num2" to 9,
        "2" to 9,
        "Num3" to 10,
        "3" to 10,
        "Num4" to 11,
        "4" to 11,
        "Num5" to 12,
        "5" to 12,
        "Num6" to 13,
        "6" to 13,
        "Num7" to 14,
        "7" to 14,
        "Num8" to 15,
        "8" to 15,
        "Num9" to 16,
        "9" to 16
    )

    fun mapKeyNameToAndroidKeyCode(key: String): Int? {
        return ANDROID_KEYCODE_MAP[key]
            ?: ANDROID_KEYCODE_MAP.entries.firstOrNull { it.key.equals(key, ignoreCase = true) }?.value
    }
}
