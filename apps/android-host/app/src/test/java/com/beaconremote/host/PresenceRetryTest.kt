package com.beaconremote.host

import kotlin.concurrent.thread
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PresenceRetryTest {
    @Test
    fun failuresBackOffToThirtySecondsAndSuccessStartsOver() {
        val retry = PresenceRetry()
        assertEquals(listOf(2_000L, 4_000L, 8_000L, 16_000L, 30_000L, 30_000L), List(6) { retry.afterFailure() })
        retry.succeeded()
        assertEquals(2_000L, retry.afterFailure())
    }

    @Test
    fun aNewNetworkRetriesAtOnceAndResetsTheBackoff() {
        val retry = PresenceRetry()
        repeat(4) { retry.afterFailure() }
        retry.networkChanged()
        // The failure that the change caused (the old network's call cancelled) waits only briefly.
        assertEquals(300L, retry.afterFailure())
        assertEquals(2_000L, retry.afterFailure())
    }

    @Test
    fun aNetworkChangeEndsAWaitUnderWay() {
        val retry = PresenceRetry()
        var early = false
        val started = System.currentTimeMillis()
        val waiting = thread { early = retry.pause(10_000L) }
        Thread.sleep(100)
        retry.networkChanged()
        waiting.join(2_000)
        assertTrue(early)
        assertTrue(System.currentTimeMillis() - started < 2_000)
        // Without a change a wait runs its course.
        val quiet = PresenceRetry()
        assertFalse(quiet.pause(50))
    }

    @Test
    fun aPushEndsAWaitButChangesNothingWhilePresenceWorks() {
        val retry = PresenceRetry()
        retry.wakeNow()
        assertEquals(2_000L, retry.afterFailure())
        val waiter = thread { assertTrue(retry.pause(20_000)) }
        while (waiter.state != Thread.State.TIMED_WAITING) Thread.sleep(5)
        retry.wakeNow()
        waiter.join(2_000)
        assertFalse(waiter.isAlive)
    }
}
