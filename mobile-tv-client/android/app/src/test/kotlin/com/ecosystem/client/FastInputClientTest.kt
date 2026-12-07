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

    @Test
    fun mouseFormattersValidateClampAndSanitize() {
        assertEquals("mouse_move 12.50 -4.25", FastInputClient.formatMouseMoveCommand(12.5, -4.25))
        assertEquals("mouse_move 2000.00 -2000.00", FastInputClient.formatMouseMoveCommand(9999.0, -9999.0))
        assertNull(FastInputClient.formatMouseMoveCommand(Double.NaN, 1.0))
        assertNull(FastInputClient.formatMouseMoveCommand(1.0, Double.POSITIVE_INFINITY))

        assertEquals("mouse_click left click", FastInputClient.formatMouseClickCommand("LEFT", "click"))
        assertEquals("mouse_click right down", FastInputClient.formatMouseClickCommand("right", "DOWN"))
        assertEquals("mouse_click middle up", FastInputClient.formatMouseClickCommand("middle", "up"))
        assertNull(FastInputClient.formatMouseClickCommand("hack;rm", "click"))
        assertNull(FastInputClient.formatMouseClickCommand("left", "hold"))

        assertEquals("mouse_scroll 0.00 -3.50", FastInputClient.formatMouseScrollCommand(0.0, -3.5))
        assertEquals("mouse_scroll -500.00 500.00", FastInputClient.formatMouseScrollCommand(-1200.0, 1200.0))
        assertNull(FastInputClient.formatMouseScrollCommand(Double.NaN, 0.0))
    }
}
