package com.ecosystem.client

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TvMediaDumpsysParserTest {

    @Test
    fun parsesArabicYoutubePlaybackAndStreamMusicVolume() {
        val dumpsys = """
            Sessions Stack - have 1 sessions:
              package=com.google.android.youtube.tv
              active=true
              state=PlaybackState {state=3, position=45210, buffered position=0, speed=1.0, updated=12345, actions=823, custom actions=[], active item id=-1, error=null}
              metadata: size=4, description=القرآن الكريم بصوت جميل, القارئ, القناة المباركة
            ===ECOSYSTEM_AUDIO===
            - STREAM_MUSIC:
              Muted: false
              Min: 0
              Max: 100
              Current: 2 (speaker): 34, 400 (hdmi): 34
        """.trimIndent()

        val snap = TvMediaDumpsysParser.parse(dumpsys)
        assertNotNull(snap)
        snap!!
        assertEquals("YouTube", snap.player)
        assertEquals("com.google.android.youtube.tv", snap.packageName)
        assertEquals("playing", snap.status)
        assertEquals("القرآن الكريم بصوت جميل", snap.title)
        assertEquals("القارئ", snap.artist)
        assertEquals("القناة المباركة", snap.album)
        assertEquals(34, snap.volumeIndex)
        assertEquals(100, snap.volumeMax)
        assertEquals(0.34f, snap.volume!!, 0.001f)
        assertFalse(snap.muted)
        assertEquals(45210L, snap.positionMs)
        assertTrue(snap.canPrev)
        assertTrue(snap.canNext)
    }

    @Test
    fun parsesPausedSessionWithCommasMutedAudioAndSerializesJson() {
        val dumpsys = """
            Sessions Stack - have 2 sessions:
              package=com.spotify.tv.android
              active=false
              state=PlaybackState {state=0, position=0, actions=0}
              package=com.android.vending
              active=true
              state=PlaybackState {state=2, position=12000, actions=0}
              metadata: size=3, description=Part 1, The Return, Composer Name, null
            ===ECOSYSTEM_AUDIO===
            - STREAM_MUSIC:
              Muted: true
              Min: 0
              Max: 15
              streamVolume: 6
        """.trimIndent()

        val snap = TvMediaDumpsysParser.parse(dumpsys)
        assertNotNull(snap)
        snap!!
        assertEquals("Play Store", snap.player)
        assertEquals("paused", snap.status)
        assertEquals("Part 1, The Return", snap.title)
        assertEquals("Composer Name", snap.artist)
        assertEquals(6, snap.volumeIndex)
        assertEquals(15, snap.volumeMax)
        assertEquals(0.4f, snap.volume!!, 0.001f)
        assertTrue(snap.muted)

        val json = TvMediaDumpsysParser.toMediaStateJson("tv-1", 9999L, snap)
        assertTrue(json.contains("\"type\":\"media_state\""))
        assertTrue(json.contains("\"target\":\"tv\""))
        assertTrue(json.contains("\"player\":\"Play Store\""))
        assertTrue(json.contains("\"muted\":true"))
        assertTrue(json.contains("\"position_ms\":12000"))
    }

    @Test
    fun emptyStackWithVolumeReportsIdleTvOrNullWithoutAudio() {
        assertNull(TvMediaDumpsysParser.parse("Sessions Stack - have 0 sessions:\n===ECOSYSTEM_AUDIO===\n"))

        val idleWithAudio = """
            Sessions Stack - have 0 sessions:
            ===ECOSYSTEM_AUDIO===
            - STREAM_MUSIC:
              Muted: false
              Min: 0
              Max: 100
              Current: 2 (speaker): 25
        """.trimIndent()
        val snap = TvMediaDumpsysParser.parse(idleWithAudio)
        assertNotNull(snap)
        snap!!
        assertEquals("Android TV", snap.player)
        assertEquals("stopped", snap.status)
        assertEquals("", snap.title)
        assertEquals(0.25f, snap.volume!!, 0.001f)
    }
}
