package com.ecosystem.client

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class VoiceSearchPolicyTest {
    @Test
    fun `speechRmsToEstimatedDbfs maps Android rmsDb onto calibrated dBFS range`() {
        assertEquals(-57f, VoiceSearchPolicy.speechRmsToEstimatedDbfs(-2f), 0.1f)
        assertEquals(-5f, VoiceSearchPolicy.speechRmsToEstimatedDbfs(20f), 0.1f)
        assertEquals(-90f, VoiceSearchPolicy.speechRmsToEstimatedDbfs(Float.NaN), 0.1f)
        val normalVoice = VoiceSearchPolicy.speechRmsToEstimatedDbfs(8f)
        assertTrue("Expected ~-22 dBFS, got $normalVoice", normalVoice in -25f..-18f)
    }

    @Test
    fun `normalizeSpeechLocale resolves short codes and auto default`() {
        assertNull(VoiceSearchPolicy.normalizeSpeechLocale(null))
        assertNull(VoiceSearchPolicy.normalizeSpeechLocale("auto"))
        assertEquals("ar-MA", VoiceSearchPolicy.normalizeSpeechLocale("ar"))
        assertEquals("fr-FR", VoiceSearchPolicy.normalizeSpeechLocale("FR"))
        assertEquals("en-US", VoiceSearchPolicy.normalizeSpeechLocale("en"))
        assertEquals("en-GB", VoiceSearchPolicy.normalizeSpeechLocale("en-GB"))
    }

    @Test
    fun `buildDirectTvSearchUri encodes Arabic and app specific deep links`() {
        val yt = VoiceSearchPolicy.buildDirectTvSearchUri("youtube", "عالم الحيوان")
        assertEquals("com.google.android.youtube.tv", yt.second)
        assertTrue(yt.first.startsWith("https://www.youtube.com/results?search_query="))
        assertTrue(yt.first.contains("%D8%B9"))

        val sp = VoiceSearchPolicy.buildDirectTvSearchUri("com.spotify.tv.android", "daft punk")
        assertEquals("com.spotify.tv.android", sp.second)
        assertEquals("spotify:search:daft%20punk", sp.first)

        val play = VoiceSearchPolicy.buildDirectTvSearchUri("com.android.vending", "vlc player")
        assertEquals("com.android.vending", play.second)
        assertEquals("market://search?q=vlc%20player", play.first)

        val prime = VoiceSearchPolicy.buildDirectTvSearchUri("prime", "reacher")
        assertEquals("com.amazon.amazonvideo.livingroom", prime.second)
        assertEquals("https://app.primevideo.com/search?phrase=reacher", prime.first)

        val fallback = VoiceSearchPolicy.buildDirectTvSearchUri(null, "  nature\n4k  ")
        assertNull(fallback.second)
        assertEquals("nature 4k", fallback.first)
    }
}
