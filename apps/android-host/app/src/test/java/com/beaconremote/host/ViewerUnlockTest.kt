package com.beaconremote.host

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ViewerUnlockTest {
    @Test
    fun onlyASessionThatConnectedWithoutAskingMayUnlock() {
        assertTrue(ViewerUnlock.allowed(unattendedSession = true, ownerOptIn = true))
        assertFalse(ViewerUnlock.allowed(unattendedSession = true, ownerOptIn = false))
        // A session somebody approved on the phone never works the lock screen, whatever the owner's setting.
        assertFalse(ViewerUnlock.allowed(unattendedSession = false, ownerOptIn = true))
        assertFalse(ViewerUnlock.allowed(unattendedSession = false, ownerOptIn = false))
    }

    @Test
    fun aLockedPhoneIsReachableOnlyWhenUnlockingIsAllowed() {
        assertTrue(ViewerUnlock.reachable(unlockAllowed = false, keyguardLocked = false, deviceLocked = false))
        assertFalse(ViewerUnlock.reachable(unlockAllowed = false, keyguardLocked = true, deviceLocked = false))
        assertFalse(ViewerUnlock.reachable(unlockAllowed = false, keyguardLocked = false, deviceLocked = true))
        assertFalse(ViewerUnlock.reachable(unlockAllowed = false, keyguardLocked = true, deviceLocked = true))
        assertTrue(ViewerUnlock.reachable(unlockAllowed = true, keyguardLocked = true, deviceLocked = true))
    }

    @Test
    fun thePersonHoldingThePhoneIsAskedOnlyPastItsLock() {
        assertTrue(ViewerUnlock.mayAskHolder(keyguardLocked = false, deviceLocked = false))
        assertFalse(ViewerUnlock.mayAskHolder(keyguardLocked = true, deviceLocked = false))
        assertFalse(ViewerUnlock.mayAskHolder(keyguardLocked = false, deviceLocked = true))
        assertFalse(ViewerUnlock.mayAskHolder(keyguardLocked = true, deviceLocked = true))
    }
}
