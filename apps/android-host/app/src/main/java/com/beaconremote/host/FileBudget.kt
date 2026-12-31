package com.beaconremote.host

/**
 * Limits for the files channel that hold before a message is copied and queued, and across the whole session.
 *
 * [queued] counts bytes copied from the channel and still waiting for the file thread, so a viewer that sends faster
 * than the phone can write cannot fill its memory. [saved] counts bytes received in this session; it is kept by the
 * session, not by one connection, so a reconnect does not start it again.
 */
class FileBudget(
    private val mostQueued: Long = MOST_QUEUED,
    private val mostSaved: Long = FileReceiver.MAX_SESSION,
) {
    private var queued = 0L
    private var saved = 0L

    /** Takes room for [size] bytes waiting in the queue; false when that would pass the limit (the message is dropped). */
    @Synchronized fun queue(size: Int): Boolean {
        if (size < 0 || queued + size > mostQueued) return false
        queued += size
        return true
    }

    /** The file thread is done with a message that [queue] let in. */
    @Synchronized fun dequeued(size: Int) {
        queued = maxOf(0L, queued - size)
    }

    /** Whether a file of [size] bytes still fits in what this session may receive. */
    @Synchronized fun fits(size: Long): Boolean = size >= 0 && saved + size <= mostSaved

    /** A file of [size] bytes arrived intact. */
    @Synchronized fun saved(size: Long) {
        saved += maxOf(0L, size)
    }

    companion object {
        /** Up to this many bytes may wait for the file thread at once: about 256 of the largest pieces. */
        const val MOST_QUEUED = 16L * 1024 * 1024

        /** Room left free on the phone after a file is saved. */
        const val FREE_RESERVE = 128L * 1024 * 1024

        /** The longest control message on the files channel (an offer, an end, a reply). */
        const val MAX_TEXT = 16 * 1024

        /**
         * Whether a message may be copied and queued at all. File pieces come only from a viewer with file permission and
         * are at most one piece long; control messages are short. Everything else is dropped where it arrives.
         */
        fun admits(binary: Boolean, size: Int, permitted: Boolean): Boolean =
            if (binary) permitted && size > 4 && size <= 4 + FileReceiver.MAX_CHUNK else size in 1..MAX_TEXT

        /** Whether a file of [size] bytes leaves the reserve free. An unknown amount of free space ([free] null) does not refuse. */
        fun roomFor(free: Long?, size: Long): Boolean = free == null || free - size >= FREE_RESERVE
    }
}
