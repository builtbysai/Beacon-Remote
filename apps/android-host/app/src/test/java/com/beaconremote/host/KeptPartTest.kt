package com.beaconremote.host

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class KeptPartTest {
    private val released = mutableListOf<String>()
    private val kept = KeptPart<String> { released += it }

    @Test
    fun theSameFileCarriesOnAndOnlyOnce() {
        kept.keep("a.bin", 10, "part")
        assertEquals("part", kept.take("a.bin", 10, false))
        assertNull(kept.take("a.bin", 10, false))
        kept.end()
        assertEquals(emptyList<String>(), released)
    }

    @Test
    fun anotherFileOrAFreshStartReleasesThePart() {
        kept.keep("a.bin", 10, "one")
        assertNull(kept.take("a.bin", 11, false))
        kept.keep("a.bin", 10, "two")
        assertNull(kept.take("b.bin", 10, false))
        kept.keep("a.bin", 10, "three")
        assertNull(kept.take("a.bin", 10, true))
        assertEquals(listOf("one", "two", "three"), released)
    }

    @Test
    fun nothingStaysAfterTheSession() {
        kept.keep("a.bin", 10, "one")
        kept.end()
        // A connection that closes a moment after the session.
        kept.keep("a.bin", 10, "two")
        assertNull(kept.take("a.bin", 10, false))
        assertEquals(listOf("one", "two"), released)
    }
}
