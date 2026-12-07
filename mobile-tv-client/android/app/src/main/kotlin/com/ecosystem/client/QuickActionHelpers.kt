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
        longPress: Boolean = false
    ): String {
        val sb = StringBuilder()
        sb.append("{\"type\":\"key_action\",\"device_id\":\"").append(escapeJson(deviceId)).append('"')
        sb.append(",\"timestamp\":").append(timestampMs)
        sb.append(",\"key\":\"").append(escapeJson(key)).append('"')
        if (longPress) {
            sb.append(",\"long_press\":true")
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

    fun normalizeLaunchAction(raw: String?): String? {
        val cleaned = raw?.trim()?.lowercase() ?: return null
        return if (cleaned in VALID_ACTIONS) cleaned else null
    }
}
