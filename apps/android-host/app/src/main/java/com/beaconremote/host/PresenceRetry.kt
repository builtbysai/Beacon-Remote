package com.beaconremote.host

/**
 * When to ask the server again after presence failed. Failures back off (2 s doubling to 30 s) so a phone without a
 * network does not drain its battery; a change of network (Wi-Fi to mobile data, back in range) means the next try
 * can succeed, so it resets the backoff and ends any wait at once.
 */
class PresenceRetry(
    private val first: Long = 2_000L,
    private val most: Long = 30_000L,
    private val afterChange: Long = 300L,
) {
    private val lock = Object()
    private var delay = first
    private var changed = false
    private var waiting = false

    /** Presence worked: the next failure starts from the shortest wait again. */
    fun succeeded() = synchronized(lock) { delay = first }

    /** How long to wait after a failure (and doubles the next one), shorter when the network just changed. */
    fun afterFailure(): Long =
        synchronized(lock) {
            if (changed) {
                changed = false
                delay = first
                return afterChange
            }
            val wait = delay
            delay = minOf(delay * 2, most)
            wait
        }

    /** The network changed: retry soon, and wake a wait already under way. */
    fun networkChanged() =
        synchronized(lock) {
            changed = true
            delay = first
            lock.notifyAll()
        }

    /** A push says something is waiting: ends a wait under way. Without one, nothing changes. */
    fun wakeNow() = synchronized(lock) { if (waiting) networkChanged() }

    /** Waits up to [millis], ending early on a network change. True when it ended early. */
    fun pause(millis: Long): Boolean =
        synchronized(lock) {
            val until = System.currentTimeMillis() + millis
            waiting = true
            try {
                while (!changed) {
                    val left = until - System.currentTimeMillis()
                    if (left <= 0) return false
                    lock.wait(left)
                }
                true
            } finally {
                waiting = false
            }
        }
}
