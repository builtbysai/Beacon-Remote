package com.beaconremote.host

import java.io.ByteArrayInputStream
import java.io.IOException
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ServerReplyTest {
    @Test
    fun aReplyIsReadUpToItsLimit() {
        val reply = "{\"ok\":true,\"name\":\"Bürokratie\"}"
        assertEquals(reply, ServerReply.text(ByteArrayInputStream(reply.toByteArray(Charsets.UTF_8)), 64))
        val exact = "x".repeat(64)
        assertEquals(exact, ServerReply.text(ByteArrayInputStream(exact.toByteArray()), 64))
    }

    @Test(expected = IOException::class)
    fun aReplyLongerThanTheLimitFails() {
        ServerReply.text(ByteArrayInputStream(ByteArray(65) { 'x'.code.toByte() }), 64)
    }

    @Test
    fun theWaitBetweenPresenceCallsIsBounded() {
        assertEquals(15_000L, ServerReply.pollPause(15_000, early = false))
        assertEquals(0L, ServerReply.pollPause(0, early = false))
        assertEquals(0L, ServerReply.pollPause(-5, early = false))
        assertEquals(ServerReply.MOST_PAUSE, ServerReply.pollPause(Long.MAX_VALUE, early = false))
        assertEquals(ServerReply.EARLY_PAUSE, ServerReply.pollPause(Long.MAX_VALUE, early = true))
    }

    @Test
    fun onlyAWellFormedRequestIsHandled() {
        val id = "3f2b6c1e-8a4d-4c2b-9e7f-0a1b2c3d4e5f"
        val token = "A".repeat(43)
        assertTrue(ServerReply.usableGrant(id, token))
        assertTrue(ServerReply.usableGrant(id.uppercase(), "abc_DEF-123456789"))
        assertFalse(ServerReply.usableGrant(null, token))
        assertFalse(ServerReply.usableGrant("", token))
        assertFalse(ServerReply.usableGrant("$id&wait=1", token))
        assertFalse(ServerReply.usableGrant("not-a-uuid", token))
        assertFalse(ServerReply.usableGrant(id, null))
        assertFalse(ServerReply.usableGrant(id, ""))
        assertFalse(ServerReply.usableGrant(id, "short"))
        assertFalse(ServerReply.usableGrant(id, "has space in it 12345"))
        assertFalse(ServerReply.usableGrant(id, "line\nbreak1234567890"))
        assertFalse(ServerReply.usableGrant(id, "x".repeat(513)))
    }
}
