package com.ecosystem.client

data class TvMediaSnapshot(
    val player: String,
    val packageName: String?,
    val status: String,
    val title: String,
    val artist: String?,
    val album: String?,
    val volume: Float?,
    val volumeIndex: Int?,
    val volumeMax: Int?,
    val muted: Boolean,
    val positionMs: Long?,
    val durationMs: Long? = null,
    val canSeek: Boolean = false,
    val canNext: Boolean,
    val canPrev: Boolean
)

/**
 * Pure-JVM parser for `dumpsys media_session` + `dumpsys audio` (`STREAM_MUSIC`)
 * emitted by `FastInputDaemon`'s `query_media` command on Android TV.
 */
object TvMediaDumpsysParser {
    private data class MutableSession(
        val pkg: String,
        var active: Boolean = false,
        var statusCode: Int = 0,
        var positionMs: Long? = null,
        var speed: Double = 1.0,
        var updatedMs: Long? = null,
        var actions: Long = 0L,
        var description: String? = null
    )

    fun friendlyPlayerName(pkg: String): String {
        return when (pkg.trim()) {
            "com.google.android.youtube.tv",
            "com.google.android.youtube",
            "com.liskovsoft.smarttubetv",
            "app.rvx.android.youtube" -> "YouTube"
            "com.google.android.apps.youtube.music",
            "com.google.android.youtube.tvmusic" -> "YouTube Music"
            "com.netflix.ninja", "com.netflix.mediaclient" -> "Netflix"
            "com.spotify.tv.android", "com.spotify.music" -> "Spotify"
            "com.stremio.one", "com.stremio" -> "Stremio"
            "com.amazon.amazonvideo.livingroom" -> "Prime Video"
            "net.mbc.shahidTV", "net.mbc.shahid" -> "Shahid"
            "com.iptvsmartflixplayer" -> "SmartFlix"
            "com.ytv.pronew" -> "YTV Pro"
            "com.android.vending" -> "Play Store"
            "com.plexapp.android" -> "Plex"
            "org.xbmc.kodi" -> "Kodi"
            "org.videolan.vlc" -> "VLC"
            else -> {
                val tail = pkg.substringAfterLast('.').ifBlank { pkg }
                tail.replaceFirstChar { if (it.isLowerCase()) it.titlecase() else it.toString() }
            }
        }
    }

    private fun extractIntField(line: String, key: String): Long? {
        val idx = line.indexOf(key)
        if (idx < 0) return null
        val rest = line.substring(idx + key.length)
        val num = rest.takeWhile { it.isDigit() || it == '-' }
        return num.toLongOrNull()
    }

    private fun parseDescription(raw: String): Triple<String, String?, String?> {
        val trimmed = raw.trim()
        if (trimmed.isEmpty() || trimmed == "null") return Triple("", null, null)
        fun cleanOpt(s: String?): String? {
            val t = s?.trim() ?: return null
            return if (t.isEmpty() || t == "null") null else t
        }
        val parts = trimmed.split(", ")
        return when {
            parts.size >= 3 -> {
                val title = parts.subList(0, parts.size - 2).joinToString(", ").trim()
                val artist = cleanOpt(parts[parts.size - 2])
                val album = cleanOpt(parts[parts.size - 1])
                Triple(title, artist, album)
            }
            parts.size == 2 -> Triple(parts[0].trim(), cleanOpt(parts[1]), null)
            else -> Triple(trimmed, null, null)
        }
    }

    private fun parseAudioMusic(audioSection: String?): Triple<Int, Int, Boolean>? {
        if (audioSection.isNullOrBlank()) return null
        var inMusic = false
        var muted = false
        var minV = 0
        var maxV = 100
        var volIdx: Int? = null
        for (raw in audioSection.lines()) {
            val line = raw.trim()
            if (line.contains("STREAM_MUSIC:")) {
                inMusic = true
                continue
            }
            if (!inMusic) continue
            if (line.startsWith("- STREAM_") && !line.contains("STREAM_MUSIC")) break
            if (line.startsWith("Muted:") && !line.contains("Internally")) {
                muted = line.contains("true", ignoreCase = true)
            } else if (line.startsWith("Min:")) {
                minV = line.substringAfter("Min:").trim().toIntOrNull() ?: minV
            } else if (line.startsWith("Max:")) {
                maxV = line.substringAfter("Max:").trim().toIntOrNull()?.coerceAtLeast(1) ?: maxV
            } else if (line.startsWith("streamVolume:")) {
                volIdx = line.substringAfter("streamVolume:").trim().toIntOrNull() ?: volIdx
            } else if (line.startsWith("Current:")) {
                val speakerMatch = Regex("""\d+\s*\(speaker\):\s*(\d+)""").find(line)
                if (speakerMatch != null) {
                    volIdx = speakerMatch.groupValues[1].toIntOrNull() ?: volIdx
                } else if (volIdx == null) {
                    val firstNum = Regex(""":\s*(\d+)""").find(line)
                    if (firstNum != null) {
                        volIdx = firstNum.groupValues[1].toIntOrNull() ?: volIdx
                    }
                }
            }
        }
        val span = (maxV - minV).coerceAtLeast(1)
        val idx = (volIdx ?: return null).coerceIn(minV, maxV) - minV
        return Triple(idx, span, muted)
    }

    private fun extractDoubleField(line: String, key: String): Double? {
        val idx = line.indexOf(key)
        if (idx < 0) return null
        val rest = line.substring(idx + key.length)
        val num = rest.takeWhile { it.isDigit() || it == '.' || it == '-' }
        return num.toDoubleOrNull()
    }

    fun parse(combined: String, nowElapsedMs: Long? = null): TvMediaSnapshot? {
        val parts = combined.split("===ECOSYSTEM_AUDIO===", limit = 2)
        val mediaPart = parts[0]
        val audioPart = if (parts.size > 1) parts[1] else null
        val audio = parseAudioMusic(audioPart)

        var inStack = false
        val sessions = mutableListOf<MutableSession>()
        var cur: MutableSession? = null

        for (raw in mediaPart.lines()) {
            val trimmed = raw.trim()
            if (trimmed.startsWith("Sessions Stack")) {
                inStack = true
                continue
            }
            if (!inStack) continue
            if (raw.isNotEmpty() && !raw.startsWith(" ") && !raw.startsWith("\t")) {
                break
            }
            if (trimmed.startsWith("package=")) {
                cur?.let { sessions.add(it) }
                cur = MutableSession(pkg = trimmed.removePrefix("package=").trim())
                continue
            }
            val s = cur ?: continue
            when {
                trimmed.startsWith("active=") -> {
                    s.active = trimmed.removePrefix("active=").trim().equals("true", ignoreCase = true)
                }
                trimmed.startsWith("state=PlaybackState {") -> {
                    val body = trimmed.substringAfter('{', trimmed)
                    val numericState = extractIntField(body, "state=")
                        ?: Regex("""state=[A-Z_]+\((\d+)\)""").find(body)?.groupValues?.getOrNull(1)?.toLongOrNull()
                    numericState?.let { s.statusCode = it.toInt() }
                    extractIntField(body, "position=")?.takeIf { it >= 0 }?.let { s.positionMs = it }
                    extractDoubleField(body, "speed=")?.takeIf { it.isFinite() && it >= 0.0 }?.let { s.speed = it }
                    extractIntField(body, "updated=")?.takeIf { it > 0 }?.let { s.updatedMs = it }
                    extractIntField(body, "actions=")?.takeIf { it >= 0 }?.let { s.actions = it }
                }
                trimmed.startsWith("metadata:") -> {
                    val idx = trimmed.indexOf("description=")
                    if (idx >= 0) {
                        val d = trimmed.substring(idx + "description=".length).trim()
                        if (d.isNotEmpty() && d != "null") {
                            s.description = d
                        }
                    }
                }
            }
        }
        cur?.let { sessions.add(it) }

        fun statusFor(code: Int): String = when (code) {
            3, 6 -> "playing"
            2 -> "paused"
            else -> "stopped"
        }

        val best = sessions
            .filter {
                val st = statusFor(it.statusCode)
                st == "playing" || st == "paused" || (it.active && it.description != null)
            }
            .maxByOrNull {
                val st = statusFor(it.statusCode)
                var score = 0
                if (st == "playing") score += 100 else if (st == "paused") score += 60
                if (it.active) score += 20
                if (it.description != null) score += 10
                score
            }

        val volScalar = audio?.let { (it.first.toFloat() / it.second.toFloat()).coerceIn(0f, 1f) }
        val volIdx = audio?.first
        val volMax = audio?.second
        val muted = audio?.third ?: false

        if (best != null) {
            val status = statusFor(best.statusCode)
            val player = friendlyPlayerName(best.pkg)
            val (parsedTitle, artist, album) = best.description?.let { parseDescription(it) }
                ?: Triple("", null, null)
            val title = parsedTitle.ifEmpty { "$player on TV" }
            val canPrev = best.actions == 0L || (best.actions and 16L) != 0L || (best.actions and 8L) != 0L
            val canNext = best.actions == 0L || (best.actions and 32L) != 0L || (best.actions and 64L) != 0L
            val canSeek = (best.actions and 256L) != 0L
            val livePosMs = if (
                status == "playing" &&
                best.positionMs != null &&
                best.updatedMs != null &&
                nowElapsedMs != null &&
                nowElapsedMs >= best.updatedMs!! &&
                (nowElapsedMs - best.updatedMs!!) < 12L * 3600L * 1000L
            ) {
                val spd = if (best.speed > 0.0) best.speed else 1.0
                best.positionMs!! + ((nowElapsedMs - best.updatedMs!!) * spd).toLong()
            } else {
                best.positionMs
            }
            return TvMediaSnapshot(
                player = player,
                packageName = best.pkg.takeIf { it.isNotEmpty() },
                status = status,
                title = title,
                artist = artist,
                album = album,
                volume = volScalar,
                volumeIndex = volIdx,
                volumeMax = volMax,
                muted = muted,
                positionMs = livePosMs,
                durationMs = null,
                canSeek = canSeek,
                canNext = canNext,
                canPrev = canPrev
            )
        }

        if (audio != null) {
            return TvMediaSnapshot(
                player = "Android TV",
                packageName = null,
                status = "stopped",
                title = "",
                artist = null,
                album = null,
                volume = volScalar,
                volumeIndex = volIdx,
                volumeMax = volMax,
                muted = muted,
                positionMs = null,
                canNext = false,
                canPrev = false
            )
        }
        return null
    }

    fun toMediaStateJson(deviceId: String, timestampMs: Long, snap: TvMediaSnapshot): String {
        val esc = QuickActionHelpers::escapeJson
        val sb = StringBuilder(256)
        sb.append("{\"type\":\"media_state\",\"device_id\":\"").append(esc(deviceId)).append('"')
        sb.append(",\"timestamp\":").append(timestampMs)
        sb.append(",\"player\":\"").append(esc(snap.player)).append('"')
        sb.append(",\"status\":\"").append(esc(snap.status)).append('"')
        sb.append(",\"title\":\"").append(esc(snap.title)).append('"')
        sb.append(",\"target\":\"tv\"")
        sb.append(",\"muted\":").append(snap.muted)
        sb.append(",\"can_next\":").append(snap.canNext)
        sb.append(",\"can_prev\":").append(snap.canPrev)
        if (snap.artist != null) {
            sb.append(",\"artist\":\"").append(esc(snap.artist)).append('"')
        }
        if (snap.album != null) {
            sb.append(",\"album\":\"").append(esc(snap.album)).append('"')
        }
        if (snap.volume != null) {
            sb.append(",\"volume\":")
                .append(String.format(java.util.Locale.US, "%.4f", snap.volume.coerceIn(0f, 1f)))
        }
        if (snap.packageName != null) {
            sb.append(",\"package_name\":\"").append(esc(snap.packageName)).append('"')
        }
        if (snap.positionMs != null) {
            sb.append(",\"position_ms\":").append(snap.positionMs)
        }
        if (snap.durationMs != null && snap.durationMs > 0L) {
            sb.append(",\"duration_ms\":").append(snap.durationMs)
        }
        sb.append(",\"can_seek\":").append(snap.canSeek)
        sb.append('}')
        return sb.toString()
    }
}
