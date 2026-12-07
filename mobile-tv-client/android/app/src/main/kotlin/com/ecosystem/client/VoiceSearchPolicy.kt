package com.ecosystem.client

import java.net.URLEncoder

/**
 * Pure JVM-testable helpers for Phone-Mic & Closest-Mic TV Voice Search.
 */
object VoiceSearchPolicy {
    /**
     * Converts Android `SpeechRecognizer.onRmsChanged` values (~ -2.0..12.0 dB relative)
     * into calibrated estimated dBFS (~ -57..-8 dBFS) so Phone mic peaks can be compared
     * directly against PC `parec` dBFS measurements.
     */
    fun speechRmsToEstimatedDbfs(rmsDb: Float): Float {
        if (rmsDb.isNaN() || rmsDb.isInfinite()) return -90f
        return (-50f + rmsDb * 3.5f).coerceIn(-90f, -5f)
    }

    /**
     * Maps Ecosystem short language codes (`"auto"`, `"ar"`, `"fr"`, `"en"`, etc.) to
     * BCP-47 tags understood by Android `SpeechRecognizer`, or `null` for device default.
     */
    fun normalizeSpeechLocale(code: String?): String? {
        val raw = code?.trim() ?: return null
        if (raw.isEmpty() || raw.equals("auto", ignoreCase = true)) return null
        return when (raw.lowercase()) {
            "ar" -> "ar-MA"
            "fr" -> "fr-FR"
            "en" -> "en-US"
            "es" -> "es-ES"
            else -> if (raw.length <= 20) raw else null
        }
    }

    /**
     * Builds a safe URL-encoded deep link and optional target TV package for direct
     * Phone -> TV voice search without depending on the TV's microphone.
     */
    fun buildDirectTvSearchUri(appHint: String?, query: String): Pair<String, String?> {
        val clean = query
            .map { if (it.isISOControl()) ' ' else it }
            .joinToString("")
            .trim()
            .replace(Regex("\\s+"), " ")
        val encoded = URLEncoder.encode(clean, "UTF-8").replace("+", "%20")
        val hint = (appHint ?: "").lowercase()
        return when {
            hint.contains("youtube") -> Pair(
                "https://www.youtube.com/results?search_query=$encoded",
                "com.google.android.youtube.tv"
            )
            hint.contains("vending") || hint.contains("play") || hint.contains("store") -> Pair(
                "market://search?q=$encoded",
                "com.android.vending"
            )
            hint.contains("amazonvideo") || hint.contains("prime") -> Pair(
                "https://app.primevideo.com/search?phrase=$encoded",
                "com.amazon.amazonvideo.livingroom"
            )
            hint.contains("spotify") -> Pair(
                "spotify:search:$encoded",
                "com.spotify.tv.android"
            )
            hint.contains("netflix") -> Pair(
                "https://www.netflix.com/search?q=$encoded",
                "com.netflix.ninja"
            )
            hint.contains("stremio") -> Pair(
                "stremio:///search?search=$encoded",
                "com.stremio.one"
            )
            else -> Pair(clean, null)
        }
    }
}
