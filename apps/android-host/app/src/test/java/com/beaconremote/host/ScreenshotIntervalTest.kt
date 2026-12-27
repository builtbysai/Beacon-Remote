package com.beaconremote.host

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ScreenshotIntervalTest {
    @Test
    fun theNextScreenshotIsAskedForWhenAndroidAllowsItCountingTheWorkSinceTheLast() {
        assertEquals(340L, untilNextScreenshot(1_000L, 1_000L))
        assertEquals(290L, untilNextScreenshot(1_000L, 1_050L))
        assertEquals(0L, untilNextScreenshot(1_000L, 1_340L))
        assertEquals(0L, untilNextScreenshot(1_000L, 9_000L))
    }

    @Test
    fun oneUnansweredScreenshotDoesNotEndTheSession() {
        assertFalse(screenSilent(1_000L, 3_500L))
        assertTrue(screenSilent(1_000L, 16_000L))
    }
}
