package com.beaconremote.host

import android.content.Intent
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class BootReceiverTest {
    @Test
    fun availabilityResumesAfterARestartAndAfterAnUpdateOfThisAppOnly() {
        assertTrue(restartsAvailability(Intent.ACTION_BOOT_COMPLETED))
        assertTrue(restartsAvailability(Intent.ACTION_MY_PACKAGE_REPLACED))
        // Another app's update, or anything else, does not.
        assertFalse(restartsAvailability(Intent.ACTION_PACKAGE_REPLACED))
        assertFalse(restartsAvailability(null))
    }
}
