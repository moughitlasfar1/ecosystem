package com.ecosystem.client

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class FastInputClientTest {
    @Test
    fun clipEncodeAndDecodeRoundtripSupportsAsciiArabicAndNewlines() {
        val samples = listOf(
            "Hello Ecosystem v1.7.3",
            "مرحبا بك في التلفاز\nسطر ثاني 👍",
            "https://example.com/watch?v=dQw4w9WgXcQ&t=42"
        )
        for (sample in samples) {
            val cmd = FastInputClient.encodeClipSetCommand(sample)
            val b64 = cmd.removePrefix("clip_set ")
            assertEquals(sample, FastInputClient.decodeClipGetReply("CLIP $b64"))
        }
    }

    @Test
    fun decodeClipGetReplyRejectsEmptyAndInvalidReplies() {
        assertNull(FastInputClient.decodeClipGetReply(null))
        assertNull(FastInputClient.decodeClipGetReply(""))
        assertNull(FastInputClient.decodeClipGetReply("CLIP "))
        assertNull(FastInputClient.decodeClipGetReply("CLIP   "))
        assertNull(FastInputClient.decodeClipGetReply("ERR"))
        assertNull(FastInputClient.decodeClipGetReply("CLIP !!!not_base64!!!"))
    }
}
