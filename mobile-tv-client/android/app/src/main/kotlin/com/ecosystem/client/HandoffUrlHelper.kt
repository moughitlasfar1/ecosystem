package com.ecosystem.client

/**
 * Pure Kotlin helper for safe cross-device Handoff URLs and timestamp resume.
 * Symmetric with Rust (`desktop_notify.rs`) and Dart (`handoff_url.dart`).
 */
object HandoffUrlHelper {
    private val YOUTUBE_HOSTS = setOf(
        "youtube.com",
        "www.youtube.com",
        "m.youtube.com",
        "music.youtube.com",
        "youtu.be"
    )

    fun isSafeWebUrl(url: String): Boolean {
        val trimmed = url.trim()
        if (trimmed.isEmpty() || trimmed.length > 4096 || trimmed.contains('\n') || trimmed.contains('\r')) {
            return false
        }
        val lower = trimmed.lowercase()
        return lower.startsWith("https://") || lower.startsWith("http://")
    }

    fun isMediaTimestampHost(url: String): Boolean {
        val host = extractHost(url)
        val path = extractPath(url).lowercase()
        return YOUTUBE_HOSTS.contains(host) ||
            host == "vimeo.com" || host == "www.vimeo.com" ||
            ((host == "twitch.tv" || host == "www.twitch.tv") && path.startsWith("videos/"))
    }

    fun formatTimestamp(positionMs: Long): String {
        if (positionMs < 0L) return "0:00"
        val total = positionMs / 1000L
        val h = total / 3600L
        val m = (total % 3600L) / 60L
        val s = total % 60L
        return if (h > 0) {
            String.format("%d:%02d:%02d", h, m, s)
        } else {
            String.format("%d:%02d", m, s)
        }
    }

    fun extractTimestampMs(url: String): Long? {
        val trimmed = url.trim()
        if (!isSafeWebUrl(trimmed)) return null
        val hashIdx = trimmed.indexOf('#')
        val withoutFrag = if (hashIdx >= 0) trimmed.substring(0, hashIdx) else trimmed
        val frag = if (hashIdx >= 0) trimmed.substring(hashIdx + 1) else ""

        val qIdx = withoutFrag.indexOf('?')
        if (qIdx >= 0) {
            val query = withoutFrag.substring(qIdx + 1)
            for (part in query.split('&')) {
                val kv = part.split('=', limit = 2)
                if (kv.size == 2 && (kv[0] == "t" || kv[0] == "start")) {
                    parseDurationSecs(kv[1])?.let { return it * 1000L }
                }
            }
        }
        if (frag.startsWith("t=")) {
            parseDurationSecs(frag.removePrefix("t="))?.let { return it * 1000L }
        }
        return null
    }

    fun applyTimestamp(url: String, positionMs: Long?): String {
        val trimmed = url.trim()
        if (positionMs == null || positionMs < 1000L || !isSafeWebUrl(trimmed)) {
            return trimmed
        }
        val secs = positionMs / 1000L
        val hashIdx = trimmed.indexOf('#')
        val withoutFrag = if (hashIdx >= 0) trimmed.substring(0, hashIdx) else trimmed
        val qIdx = withoutFrag.indexOf('?')
        val base = if (qIdx >= 0) withoutFrag.substring(0, qIdx) else withoutFrag
        val query = if (qIdx >= 0) withoutFrag.substring(qIdx + 1) else ""

        val host = extractHost(trimmed)
        val pathLower = extractPath(trimmed).lowercase()

        if (YOUTUBE_HOSTS.contains(host)) {
            val params = query.split('&')
                .filter { it.isNotEmpty() && !it.startsWith("t=") && !it.startsWith("start=") }
                .toMutableList()
            params.add("t=$secs")
            return "$base?${params.joinToString("&")}"
        }

        if (host == "vimeo.com" || host == "www.vimeo.com") {
            return if (query.isNotEmpty()) "$base?$query#t=${secs}s" else "$base#t=${secs}s"
        }

        if ((host == "twitch.tv" || host == "www.twitch.tv") && pathLower.startsWith("videos/")) {
            val h = secs / 3600L
            val m = (secs % 3600L) / 60L
            val s = secs % 60L
            val params = query.split('&')
                .filter { it.isNotEmpty() && !it.startsWith("t=") }
                .toMutableList()
            params.add("t=${h}h${m}m${s}s")
            return "$base?${params.joinToString("&")}"
        }

        return trimmed
    }

    private fun extractHost(url: String): String {
        val afterScheme = url.trim().substringAfter("://", url.trim())
        return afterScheme.substringBefore('/').substringBefore('?').substringBefore('#').lowercase()
    }

    private fun extractPath(url: String): String {
        val afterScheme = url.trim().substringAfter("://", url.trim())
        val slashIdx = afterScheme.indexOf('/')
        if (slashIdx < 0) return ""
        return afterScheme.substring(slashIdx + 1).substringBefore('?').substringBefore('#')
    }

    private fun parseDurationSecs(raw: String): Long? {
        val clean = raw.trim().lowercase().trimEnd('s')
        clean.toLongOrNull()?.let { return if (it >= 0) it else null }
        val regex = Regex("""^(?:(\d+)h)?(?:(\d+)m)?(\d+)?$""")
        val m = regex.matchEntire(clean) ?: return null
        val h = m.groupValues[1].toLongOrNull() ?: 0L
        val min = m.groupValues[2].toLongOrNull() ?: 0L
        val s = m.groupValues[3].toLongOrNull() ?: 0L
        val total = h * 3600L + min * 60L + s
        return if (total > 0L) total else null
    }
}
