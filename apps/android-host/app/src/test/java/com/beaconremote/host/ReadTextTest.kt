package com.beaconremote.host

import org.junit.Assert.assertEquals
import org.junit.Test

class ReadTextTest {
    @Test
    fun screenshotsAreReadAtFullSizeAndHugePicturesFitInMemory() {
        assertEquals(1, ReadTextActivity.sampleSize(1440, 3200))
        assertEquals(1, ReadTextActivity.sampleSize(3840, 2160))
        assertEquals(4, ReadTextActivity.sampleSize(12000, 9000))
        // Sizes a broken or hostile file may claim must not overflow into "small".
        assertEquals(32, ReadTextActivity.sampleSize(65535, 65535))
    }
}
