package com.ecosystem.client

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

class OsIntegrationPolicyTest {

    @Before
    fun setUp() {
        CallAudioPolicy.reset()
    }

    @Test
    fun mediaSessionPolicyVolumeAndLifecycleGuards() {
        assertEquals(0, MediaSessionPolicy.volumeFloatToPercent(-0.4))
        assertEquals(26, MediaSessionPolicy.volumeFloatToPercent(0.26))
        assertEquals(100, MediaSessionPolicy.volumeFloatToPercent(1.5))

        assertTrue(MediaSessionPolicy.shouldHoldPlayingState("playing"))
        assertTrue(MediaSessionPolicy.shouldHoldPlayingState("PLAYING"))
        assertFalse(MediaSessionPolicy.shouldHoldPlayingState("paused"))
        assertFalse(MediaSessionPolicy.shouldHoldPlayingState("stopped"))

        assertTrue(MediaSessionPolicy.isVolumeOnlyTvPush("tv", "Android TV", "stopped", ""))
        assertFalse(MediaSessionPolicy.isVolumeOnlyTvPush("tv", "YouTube", "playing", "Video"))
        assertFalse(MediaSessionPolicy.isVolumeOnlyTvPush("pc", "Android TV", "stopped", ""))

        assertEquals(55, MediaSessionPolicy.adjustPercent(50, 1))
        assertEquals(100, MediaSessionPolicy.adjustPercent(98, 1))
        assertEquals(0, MediaSessionPolicy.adjustPercent(2, -1))
    }

    @Test
    fun callAudioPolicyPausesAndRestoresOnlyWhenTriggeredByCall() {
        assertNull(CallAudioPolicy.onCallStateChanged("IDLE", isRemotePlaying = false, hasActivePeer = true))

        // Playing remote -> pauses on RINGING, ignores duplicate OFFHOOK, resumes with play on IDLE.
        assertEquals(
            "pause",
            CallAudioPolicy.onCallStateChanged("RINGING", isRemotePlaying = true, hasActivePeer = true)
        )
        assertNull(CallAudioPolicy.onCallStateChanged("OFFHOOK", isRemotePlaying = false, hasActivePeer = true))
        assertEquals(
            "play",
            CallAudioPolicy.onCallStateChanged("IDLE", isRemotePlaying = false, hasActivePeer = true)
        )
        assertNull(CallAudioPolicy.onCallStateChanged("IDLE", isRemotePlaying = false, hasActivePeer = true))

        // Not actively playing but peer connected -> mutes on OFFHOOK, toggles unmute on IDLE.
        assertEquals(
            "volume_mute",
            CallAudioPolicy.onCallStateChanged("OFFHOOK", isRemotePlaying = false, hasActivePeer = true)
        )
        assertEquals(
            "volume_mute",
            CallAudioPolicy.onCallStateChanged("IDLE", isRemotePlaying = false, hasActivePeer = true)
        )
    }

    @Test
    fun quickActionMediaAndVolumeBuildersProduceValidJson() {
        val mediaCtrl = QuickActionHelpers.buildMediaControlPayload(
            deviceId = "phone-1",
            timestampMs = 1234L,
            action = "set_volume",
            volume = 1.4f,
            target = "tv"
        )
        assertTrue(mediaCtrl.contains("\"type\":\"media_control\""))
        assertTrue(mediaCtrl.contains("\"action\":\"set_volume\""))
        assertTrue(mediaCtrl.contains("\"volume\":1.0000"))
        assertTrue(mediaCtrl.contains("\"target\":\"tv\""))

        val keyPayload = QuickActionHelpers.buildKeyActionPayload(
            deviceId = "phone-1",
            timestampMs = 1235L,
            key = "DpadCenter",
            longPress = true
        )
        assertTrue(keyPayload.contains("\"type\":\"key_action\""))
        assertTrue(keyPayload.contains("\"key\":\"DpadCenter\""))
        assertTrue(keyPayload.contains("\"long_press\":true"))
        assertTrue(keyPayload.contains("\"target\":\"tv\""))

        assertEquals(67, QuickActionHelpers.mapKeyNameToAndroidKeyCode("Backspace"))
        assertEquals(67, QuickActionHelpers.mapKeyNameToAndroidKeyCode("Delete"))
        assertEquals(112, QuickActionHelpers.mapKeyNameToAndroidKeyCode("ForwardDelete"))
        assertEquals(66, QuickActionHelpers.mapKeyNameToAndroidKeyCode("Return"))
        assertEquals(23, QuickActionHelpers.mapKeyNameToAndroidKeyCode("DpadCenter"))
        assertEquals(24, QuickActionHelpers.mapKeyNameToAndroidKeyCode("VolumeUp"))
        assertEquals(85, QuickActionHelpers.mapKeyNameToAndroidKeyCode("MediaPlayPause"))

        val tvVol = QuickActionHelpers.buildTvVolumeMediaStatePayload(
            deviceId = "tv-1",
            timestampMs = 1236L,
            volume = 0.42f,
            muted = false
        )
        assertTrue(tvVol.contains("\"type\":\"media_state\""))
        assertTrue(tvVol.contains("\"target\":\"tv\""))
        assertTrue(tvVol.contains("\"volume\":0.4200"))
        assertTrue(tvVol.contains("\"muted\":false"))
    }

    @Test
    fun widgetPolicyFormatsPlaybackVolumeAndTogglesTargets() {
        assertEquals("tv", WidgetPolicy.toggleTarget("pc"))
        assertEquals("pc", WidgetPolicy.toggleTarget("tv"))
        assertEquals("Playing · Midnight City", WidgetPolicy.formatPlaybackLabel("playing", "Midnight City", "pc"))
        assertEquals("Paused · YouTube", WidgetPolicy.formatPlaybackLabel("paused", "YouTube", "tv"))
        assertEquals("Idle · TV", WidgetPolicy.formatPlaybackLabel("stopped", "", "tv"))
        assertEquals("TV · 42%", WidgetPolicy.formatVolumeLabel("tv", 42))
        assertEquals("🔇 TV · 42%", WidgetPolicy.formatVolumeLabel("tv", 42, muted = true))
        assertEquals("VOL · PC", WidgetPolicy.formatVolumeLabel("pc", null))
        assertEquals("ECOSYSTEM · Pixel", WidgetPolicy.formatHeaderTitle("Pixel"))
        assertEquals("ECOSYSTEM · Offline", WidgetPolicy.formatHeaderTitle(null))
    }
}
