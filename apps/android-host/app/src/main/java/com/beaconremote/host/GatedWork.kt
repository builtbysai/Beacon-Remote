package com.beaconremote.host

import java.util.concurrent.Executor
import java.util.concurrent.RejectedExecutionException
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicLong

/**
 * Work a viewer asked for that runs later on its own thread (reading the clipboard, a key on the lock screen). It runs
 * only if it is still allowed when its turn comes, not just when it was asked for: a Pause, a lost viewer or anything
 * else that makes [allowed] false in between drops it, and so does [invalidate]. The block receives a check to repeat
 * before it answers. At most [most] pieces wait at once; more are refused.
 */
class GatedWork(
    private val executor: Executor,
    private val allowed: () -> Boolean,
    private val most: Int = 16,
) {
    private val generation = AtomicLong()
    private val waiting = AtomicInteger()

    /** Queues [block]; false when it was refused at once (not allowed now, too much waiting, or the thread is gone). */
    fun submit(block: (stillAllowed: () -> Boolean) -> Unit): Boolean {
        if (!allowed()) return false
        if (waiting.incrementAndGet() > most) {
            waiting.decrementAndGet()
            return false
        }
        val asked = generation.get()
        val stillAllowed = { generation.get() == asked && allowed() }
        val task = Runnable {
            try {
                if (stillAllowed()) runCatching { block(stillAllowed) }
            } finally {
                waiting.decrementAndGet()
            }
        }
        return try {
            executor.execute(task)
            true
        } catch (_: RejectedExecutionException) {
            waiting.decrementAndGet()
            false
        }
    }

    /** Everything already waiting is dropped when its turn comes, even if it would be allowed again by then. */
    fun invalidate() {
        generation.incrementAndGet()
    }

    /** How many pieces wait now. */
    fun waiting(): Int = waiting.get()
}
