package com.ecosystem.client

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PhoneStorageHelperTest {
    @Test
    fun allowlistAcceptsOnlyTheFourPublicRoots() {
        assertTrue(PhoneStorageHelper.isAllowedFolder("camera"))
        assertTrue(PhoneStorageHelper.isAllowedFolder("screenshots"))
        assertTrue(PhoneStorageHelper.isAllowedFolder("downloads"))
        assertTrue(PhoneStorageHelper.isAllowedFolder("documents"))

        assertFalse(PhoneStorageHelper.isAllowedFolder("../../etc"))
        assertFalse(PhoneStorageHelper.isAllowedFolder("/data/data"))
        assertFalse(PhoneStorageHelper.isAllowedFolder("root"))
        assertFalse(PhoneStorageHelper.isAllowedFolder(""))
    }

    @Test
    fun relativeFilenameRejectsTraversalSubpathsAndHiddenFiles() {
        assertTrue(PhoneStorageHelper.isSafeRelativeFileName("IMG_20261206_140000.jpg"))
        assertTrue(PhoneStorageHelper.isSafeRelativeFileName("invoice-2026.pdf"))

        val badPaths = listOf("", "   ", ".env", "../secret.txt", "a/b.jpg", "a\\b.jpg", "..")
        for (bad in badPaths) {
            assertFalse("Expected rejection for: $bad", PhoneStorageHelper.isSafeRelativeFileName(bad))
        }
    }
}
