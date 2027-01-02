package com.beaconremote.host

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class HostNavTest {
    @Test
    fun backGoesToDeviceBeforeLeavingTheApp() {
        assertEquals(HostNav.Back.DEVICE_TAB, HostNav.back(paired = true, page = "access", codeShowing = false))
        assertEquals(HostNav.Back.DEVICE_TAB, HostNav.back(paired = true, page = "privacy", codeShowing = false))
        assertEquals(HostNav.Back.LEAVE, HostNav.back(paired = true, page = "device", codeShowing = false))
    }

    @Test
    fun backFromAShowingCodeCancelsIt() {
        assertEquals(HostNav.Back.CANCEL_CODE, HostNav.back(paired = false, page = "device", codeShowing = true))
        assertEquals(HostNav.Back.LEAVE, HostNav.back(paired = false, page = "device", codeShowing = false))
    }

    @Test
    fun settingsOpenOnlyWhenAndroidNoLongerAsks() {
        // Refused for good: Android answered "no" without asking.
        assertTrue(PermissionFallback.openSettings(allowed = false, answered = true, refusedBefore = false, explainNow = false))
        // The first "no": Android will still ask next time.
        assertFalse(PermissionFallback.openSettings(allowed = false, answered = true, refusedBefore = false, explainNow = true))
        // The second "no", said just now: the next press opens settings, not this one.
        assertFalse(PermissionFallback.openSettings(allowed = false, answered = true, refusedBefore = true, explainNow = false))
        // Dismissed without an answer, or allowed.
        assertFalse(PermissionFallback.openSettings(allowed = false, answered = false, refusedBefore = false, explainNow = false))
        assertFalse(PermissionFallback.openSettings(allowed = true, answered = true, refusedBefore = false, explainNow = false))
    }
}
