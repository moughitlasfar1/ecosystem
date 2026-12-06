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
        sha256Hex: String
    ): String {
        return "{\"type\":\"clipboard_sync\",\"device_id\":\"${escapeJson(deviceId)}\"," +
            "\"timestamp\":$timestampMs,\"mime_type\":\"text/plain\"," +
            "\"payload\":\"${escapeJson(text)}\",\"content_hash\":\"${escapeJson(sha256Hex)}\"}"
    }

    fun normalizeLaunchAction(raw: String?): String? {
        val cleaned = raw?.trim()?.lowercase() ?: return null
        return if (cleaned in VALID_ACTIONS) cleaned else null
    }
}
