package com.beaconremote.host

import java.util.concurrent.Executor
import java.util.concurrent.RejectedExecutionException
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class GatedWorkTest {
    /** Holds queued work until the test runs it. */
    private class Later : Executor {
        val queued = ArrayDeque<Runnable>()
        override fun execute(command: Runnable) {
            queued.addLast(command)
        }
        fun drain() {
            while (queued.isNotEmpty()) queued.removeFirst().run()
        }
    }

    @Test
    fun workQueuedBeforeAPauseDoesNotRunAfterIt() {
        val later = Later()
        var allowed = true
        val ran = mutableListOf<String>()
        val work = GatedWork(later, { allowed })
        assertTrue(work.submit { ran += "clipboard" })
        assertTrue(work.submit { ran += "key" })
        allowed = false
        later.drain()
        assertEquals(emptyList<String>(), ran)
        assertEquals(0, work.waiting())
    }

    @Test
    fun nothingIsQueuedWhileNotAllowed() {
        val later = Later()
        val work = GatedWork(later, { false })
        assertFalse(work.submit { error("must not run") })
        assertEquals(0, later.queued.size)
    }

    @Test
    fun invalidatingDropsWaitingWorkEvenIfAllowedAgain() {
        val later = Later()
        val ran = mutableListOf<Int>()
        val work = GatedWork(later, { true })
        work.submit { ran += 1 }
        work.invalidate()
        work.submit { ran += 2 }
        later.drain()
        assertEquals(listOf(2), ran)
    }

    @Test
    fun theBlockCanCheckAgainBeforeItAnswers() {
        val later = Later()
        var allowed = true
        val sent = mutableListOf<String>()
        val work = GatedWork(later, { allowed })
        work.submit { stillAllowed ->
            // A slow read: sharing is paused while it runs.
            allowed = false
            if (stillAllowed()) sent += "reply"
        }
        later.drain()
        assertEquals(emptyList<String>(), sent)
    }

    @Test
    fun theQueueIsBounded() {
        val later = Later()
        val work = GatedWork(later, { true }, most = 2)
        assertTrue(work.submit {})
        assertTrue(work.submit {})
        assertFalse(work.submit {})
        assertEquals(2, later.queued.size)
        later.drain()
        assertTrue(work.submit {})
    }

    @Test
    fun aFailingBlockOrAStoppedThreadLeavesNothingCounted() {
        val later = Later()
        val work = GatedWork(later, { true }, most = 1)
        work.submit { error("broken") }
        later.drain()
        assertEquals(0, work.waiting())
        val stopped = GatedWork(Executor { throw RejectedExecutionException() }, { true }, most = 1)
        assertFalse(stopped.submit {})
        assertEquals(0, stopped.waiting())
    }
}
