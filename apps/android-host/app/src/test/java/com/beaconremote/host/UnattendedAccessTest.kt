package com.beaconremote.host

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class UnattendedAccessTest {
    @Test fun standingPermissionNeverExtendsToSupportOrMissingLocalPermission() {
        assertTrue(UnattendedAccess.accepts(local = true, policy = true, helper = false, ready = true, known = true))
        assertFalse(UnattendedAccess.accepts(local = false, policy = true, helper = false, ready = true, known = true))
        assertFalse(UnattendedAccess.accepts(local = true, policy = false, helper = false, ready = true, known = true))
        assertFalse(UnattendedAccess.accepts(local = true, policy = true, helper = true, ready = true, known = true))
        assertFalse(UnattendedAccess.accepts(local = true, policy = true, helper = false, ready = false, known = true))
    }

    @Test fun aBrowserThisPhoneDoesNotKnowIsAskedAboutOnce() {
        assertFalse(UnattendedAccess.accepts(local = true, policy = true, helper = false, ready = true, known = false))
        assertTrue(UnattendedAccess.asksOnce(local = true, policy = true, helper = false, known = false))
        assertFalse(UnattendedAccess.asksOnce(local = true, policy = true, helper = false, known = true))
        assertFalse(UnattendedAccess.asksOnce(local = false, policy = true, helper = false, known = false))
        assertFalse(UnattendedAccess.asksOnce(local = true, policy = true, helper = true, known = false))
    }

    @Test fun aRequestWaitsForTheControlServiceOnlyWhileTheAppIsStarting() {
        assertTrue(UnattendedAccess.waitsForControl(enabled = true, connected = false, runningMillis = 1_000))
        assertFalse(UnattendedAccess.waitsForControl(enabled = true, connected = true, runningMillis = 1_000))
        assertFalse(UnattendedAccess.waitsForControl(enabled = false, connected = false, runningMillis = 1_000))
        assertFalse(UnattendedAccess.waitsForControl(enabled = true, connected = false, runningMillis = 100_000))
    }

    @Test fun presenceIsSignedForThisRunOfTheApp() {
        // The same bytes as heartbeatMessage in packages/protocol.
        assertEquals("beacon-remote:heartbeat:v2\nm\n5\nn\nr", Api.presenceMessage("m", 5, "n", "r"))
    }
}
