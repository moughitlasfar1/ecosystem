package com.ecosystem.client

import android.content.Intent
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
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

    @Test
    fun buildMousePayloads_validateClampAndFormatJson() {
        val move = QuickActionHelpers.buildMouseMovePayload(
            deviceId = "phone-1",
            timestampMs = 1700000010000L,
            dx = 9999f,
            dy = -12.5f,
            target = "tv"
        )!!
        assertTrue(move.contains("\"type\":\"mouse_move\""))
        assertTrue(move.contains("\"dx\":2000.00"))
        assertTrue(move.contains("\"dy\":-12.50"))
        assertTrue(move.contains("\"target\":\"tv\""))
        assertNull(QuickActionHelpers.buildMouseMovePayload("phone-1", 1L, Float.NaN, 1f))

        val click = QuickActionHelpers.buildMouseClickPayload(
            deviceId = "phone-1",
            timestampMs = 1700000010001L,
            button = "RIGHT",
            state = "down",
            target = "tv"
        )!!
        assertTrue(click.contains("\"type\":\"mouse_click\""))
        assertTrue(click.contains("\"button\":\"right\""))
        assertTrue(click.contains("\"state\":\"down\""))
        assertNull(QuickActionHelpers.buildMouseClickPayload("phone-1", 1L, "bad", "click"))
        assertNull(QuickActionHelpers.buildMouseClickPayload("phone-1", 1L, "left", "bad"))

        val scroll = QuickActionHelpers.buildMouseScrollPayload(
            deviceId = "phone-1",
            timestampMs = 1700000010002L,
            dx = 0f,
            dy = -999f,
            target = "tv"
        )!!
        assertTrue(scroll.contains("\"type\":\"mouse_scroll\""))
        assertTrue(scroll.contains("\"dy\":-500.00"))
        assertNull(QuickActionHelpers.buildMouseScrollPayload("phone-1", 1L, 0f, Float.POSITIVE_INFINITY))

        val hide = QuickActionHelpers.buildMouseHidePayload("phone-1", 1700000010003L, "tv")
        assertTrue(hide.contains("\"type\":\"remote_pointer\""))
        assertTrue(hide.contains("\"action\":\"mouse_hide\""))
        assertTrue(hide.contains("\"target\":\"tv\""))
    }

    @Test
    fun bootReceiver_handlesBootUnlockAndPackageReplaceActions() {
        assertTrue(BootReceiver.shouldHandleBootAction(Intent.ACTION_BOOT_COMPLETED))
        assertTrue(BootReceiver.shouldHandleBootAction(Intent.ACTION_LOCKED_BOOT_COMPLETED))
        assertTrue(BootReceiver.shouldHandleBootAction(Intent.ACTION_USER_UNLOCKED))
        assertTrue(BootReceiver.shouldHandleBootAction(Intent.ACTION_MY_PACKAGE_REPLACED))
        assertTrue(BootReceiver.shouldHandleBootAction("android.intent.action.QUICKBOOT_POWERON"))
        assertFalse(BootReceiver.shouldHandleBootAction("android.intent.action.VIEW"))
        assertFalse(BootReceiver.shouldHandleBootAction(null))
    }

    @Test
    fun mapMediaControlActionToKeyCode_mapsPlaybackActionsAndRejectsUnknown() {
        assertEquals(85, QuickActionHelpers.mapMediaControlActionToKeyCode("play_pause"))
        assertEquals(87, QuickActionHelpers.mapMediaControlActionToKeyCode("next"))
        assertEquals(88, QuickActionHelpers.mapMediaControlActionToKeyCode("previous"))
        assertEquals(86, QuickActionHelpers.mapMediaControlActionToKeyCode("stop"))
        assertNull(QuickActionHelpers.mapMediaControlActionToKeyCode("volume_up"))
        assertNull(QuickActionHelpers.mapMediaControlActionToKeyCode("unknown"))
    }
}
