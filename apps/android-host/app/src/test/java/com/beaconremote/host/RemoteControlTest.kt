package com.beaconremote.host

import com.beaconremote.host.RemoteControl.Companion.touches
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class RemoteControlTest {
    @Test
    fun `while the person is asked, pressing and typing stop but leaving does not`() {
        assertTrue(touches("button", down = true, button = "left"))
        assertTrue(touches("scroll"))
        assertTrue(touches("type_text"))
        assertTrue(touches("key", down = true))
        assertTrue(touches("clipboard_write", paste = true))
        assertFalse(touches("button", down = false, button = "left"))
        assertFalse(touches("button", down = true, button = "right"))
        assertFalse(touches("key", down = true, extendedKey = 0x47))
        assertFalse(touches("nav"))
        assertFalse(touches("keep_alive"))
    }

    @Test
    fun `while the person is asked, the lock screen is not worked either`() {
        assertTrue(touches("unlock_key"))
        assertTrue(touches("unlock_pattern"))
        assertTrue(touches("unlock_password"))
        // Turning the lock screen view on can swipe; turning it off always works.
        assertTrue(touches("unlock_view", on = true))
        assertFalse(touches("unlock_view", on = false))
    }
}
