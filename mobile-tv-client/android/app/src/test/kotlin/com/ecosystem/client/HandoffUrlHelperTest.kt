package com.ecosystem.client

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class HandoffUrlHelperTest {
    @Test
    fun validatesSafeWebUrls() {
        assertTrue(HandoffUrlHelper.isSafeWebUrl("https://www.youtube.com/watch?v=abc"))
        assertTrue(HandoffUrlHelper.isSafeWebUrl("http://192.168.1.6:8080/"))
        assertFalse(HandoffUrlHelper.isSafeWebUrl("file:///etc/passwd"))
        assertFalse(HandoffUrlHelper.isSafeWebUrl("javascript:alert(1)"))
    }

    @Test
    fun appliesAndExtractsMediaTimestamps() {
        assertEquals(
            "https://www.youtube.com/watch?v=abc123&t=125",
            HandoffUrlHelper.applyTimestamp("https://www.youtube.com/watch?v=abc123&t=10", 125_000L)
        )
        assertEquals(
            "https://youtu.be/abc123?t=62",
            HandoffUrlHelper.applyTimestamp("https://youtu.be/abc123", 62_500L)
        )
        assertEquals(
            "https://vimeo.com/123456#t=45s",
            HandoffUrlHelper.applyTimestamp("https://vimeo.com/123456", 45_000L)
        )
        assertEquals(
            "https://www.twitch.tv/videos/98765?t=1h1m5s",
            HandoffUrlHelper.applyTimestamp("https://www.twitch.tv/videos/98765", 3_665_000L)
        )
        assertEquals(
            "https://example.com/article",
            HandoffUrlHelper.applyTimestamp("https://example.com/article", 90_000L)
        )
        assertEquals(90_000L, HandoffUrlHelper.extractTimestampMs("https://youtu.be/abc?t=1m30s"))
        assertNull(HandoffUrlHelper.extractTimestampMs("https://example.com/article"))
        assertEquals("2:05", HandoffUrlHelper.formatTimestamp(125_000L))
        assertEquals("1:01:05", HandoffUrlHelper.formatTimestamp(3_665_000L))
    }
}
