package com.ecosystem.client

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class QuickActionHelpersTest {
    @Test
    fun buildFindPcPayload_formatsValidJsonWithEscapes() {
        val raw = QuickActionHelpers.buildFindPcPayload(
            deviceId = "phone-1",
            timestampMs = 1700000000000L,
            message = "Ping from \"Pixel\"\nLine2"
        )
        assertTrue(raw.contains("\"type\":\"find_device\""))
        assertTrue(raw.contains("\"target\":\"pc\""))
        assertTrue(raw.contains("\"action\":\"ring\""))
        assertTrue(raw.contains("\\\"Pixel\\\"\\nLine2"))
    }

    @Test
    fun buildClipboardPayload_embedsTextAndHash() {
        val raw = QuickActionHelpers.buildClipboardPayload(
            deviceId = "phone-1",
            timestampMs = 1700000001000L,
            text = "hello\tworld",
            sha256Hex = "abcd1234"
        )
        assertTrue(raw.contains("\"type\":\"clipboard_sync\""))
        assertTrue(raw.contains("\"mime_type\":\"text/plain\""))
        assertTrue(raw.contains("\"payload\":\"hello\\tworld\""))
        assertTrue(raw.contains("\"content_hash\":\"abcd1234\""))
    }

    @Test
    fun buildClipboardPayload_reStampsDeviceIdAndMimeTypeForRelay() {
        val textRelay = QuickActionHelpers.buildClipboardPayload(
            deviceId = "phone-relay-1",
            timestampMs = 1700000002000L,
            text = "relayed\"quote\nline",
            sha256Hex = "deadbeef",
            mimeType = "text/plain"
        )
        assertTrue(textRelay.contains("\"device_id\":\"phone-relay-1\""))
        assertTrue(textRelay.contains("\"mime_type\":\"text/plain\""))
        assertTrue(textRelay.contains("\"payload\":\"relayed\\\"quote\\nline\""))

        val imageRelay = QuickActionHelpers.buildClipboardPayload(
            deviceId = "phone-relay-1",
            timestampMs = 1700000003000L,
            text = "iVBORw0KGgo=",
            sha256Hex = "cafe1234",
            mimeType = "image/png"
        )
        assertTrue(imageRelay.contains("\"device_id\":\"phone-relay-1\""))
        assertTrue(imageRelay.contains("\"mime_type\":\"image/png\""))
        assertTrue(imageRelay.contains("\"payload\":\"iVBORw0KGgo=\""))
        assertTrue(imageRelay.contains("\"content_hash\":\"cafe1234\""))
    }

    @Test
    fun normalizeLaunchAction_acceptsKnownWidgetAndTileActions() {
        assertEquals("touchpad", QuickActionHelpers.normalizeLaunchAction("Touchpad"))
        assertEquals("remote", QuickActionHelpers.normalizeLaunchAction(" remote "))
        assertEquals("files", QuickActionHelpers.normalizeLaunchAction("files"))
        assertEquals("send_clipboard", QuickActionHelpers.normalizeLaunchAction("send_clipboard"))
        assertNull(QuickActionHelpers.normalizeLaunchAction("rm -rf"))
        assertNull(QuickActionHelpers.normalizeLaunchAction(null))
    }
}
