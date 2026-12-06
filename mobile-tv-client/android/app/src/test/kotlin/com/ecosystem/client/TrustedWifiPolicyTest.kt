package com.ecosystem.client

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TrustedWifiPolicyTest {
    @Test
    fun normalizeSsid_stripsQuotesAndRejectsUnknown() {
        assertEquals("Home_5G", TrustedWifiPolicy.normalizeSsid("  \"Home_5G\" "))
        assertNull(TrustedWifiPolicy.normalizeSsid("<unknown ssid>"))
        assertNull(TrustedWifiPolicy.normalizeSsid("   "))
        assertNull(TrustedWifiPolicy.normalizeSsid(null))
    }

    @Test
    fun isSsidAllowed_enforcesTrustedListOnlyWhenEnabled() {
        // Disabled => always allowed
        assertTrue(TrustedWifiPolicy.isSsidAllowed(false, "<unknown ssid>", ""))
        assertTrue(TrustedWifiPolicy.isSsidAllowed(false, "CoffeeShop", "Home_5G"))

        // Enabled with empty allowlist => fail closed
        assertFalse(TrustedWifiPolicy.isSsidAllowed(true, "Home_5G", ""))

        // Enabled with matching/non-matching SSIDs
        val csv = TrustedWifiPolicy.addSsidToCsv("", "\"Home_5G\"")
        val csv2 = TrustedWifiPolicy.addSsidToCsv(csv, "Studio_Mesh")
        assertTrue(TrustedWifiPolicy.isSsidAllowed(true, "\"Home_5G\"", csv2))
        assertTrue(TrustedWifiPolicy.isSsidAllowed(true, "Studio_Mesh", csv2))
        assertFalse(TrustedWifiPolicy.isSsidAllowed(true, "Cafe_Guest", csv2))
        assertFalse(TrustedWifiPolicy.isSsidAllowed(true, "<unknown ssid>", csv2))

        val removed = TrustedWifiPolicy.removeSsidFromCsv(csv2, "Home_5G")
        assertFalse(TrustedWifiPolicy.isSsidAllowed(true, "Home_5G", removed))
        assertEquals(listOf("Studio_Mesh"), TrustedWifiPolicy.parseTrustedSsids(removed))
    }
}
