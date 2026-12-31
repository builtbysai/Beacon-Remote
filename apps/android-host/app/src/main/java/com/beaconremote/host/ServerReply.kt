package com.beaconremote.host

import java.io.ByteArrayOutputStream
import java.io.IOException
import java.io.InputStream

/**
 * Checks on what the server sends back, done before anything acts on it. A reply that is too long, or a request in it
 * that is malformed, is dropped; it never takes the phone offline or holds up presence.
 */
object ServerReply {
    /** The longest reply the phone reads; a longer one fails like a lost network and is asked for again. */
    const val MAX_BYTES = 256 * 1024

    /** The longest wait between presence calls the phone accepts from a reply. */
    const val MOST_PAUSE = 60_000L

    /** The wait right after start-up, while Android connects the control service. */
    const val EARLY_PAUSE = 500L

    /** The shortest wait after a reply whose request was dropped, so a request offered again does not spin. */
    const val DROPPED_PAUSE = 2_000L

    private val UUID_TEXT = Regex("^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$")
    private val TOKEN_TEXT = Regex("^[A-Za-z0-9_-]{16,512}$")

    /** Reads [input] as UTF-8 text of at most [limit] bytes; a longer reply throws [IOException]. */
    fun text(input: InputStream, limit: Int = MAX_BYTES): String {
        val out = ByteArrayOutputStream()
        val buffer = ByteArray(8192)
        var total = 0
        while (true) {
            val count = input.read(buffer)
            if (count < 0) break
            total += count
            if (total > limit) throw IOException("The server's reply was too long")
            out.write(buffer, 0, count)
        }
        return String(out.toByteArray(), Charsets.UTF_8)
    }

    /**
     * How long to wait before the next presence call: what the reply asked for, kept between none and [MOST_PAUSE], and
     * at least [DROPPED_PAUSE] when its request was [dropped].
     */
    fun pollPause(asked: Long, early: Boolean, dropped: Boolean = false): Long {
        val pause = if (early) EARLY_PAUSE else asked.coerceIn(0L, MOST_PAUSE)
        return if (dropped) maxOf(pause, DROPPED_PAUSE) else pause
    }

    /**
     * Whether a request in a presence reply can be handled at all: an id the server would accept back (a UUID) and a
     * bearer token of plain characters. Anything else is dropped without answering it.
     */
    fun usableGrant(id: String?, token: String?): Boolean = usableId(id) && token != null && TOKEN_TEXT.matches(token)

    /** A request id the server accepts back as handled. */
    fun usableId(id: String?): Boolean = id != null && UUID_TEXT.matches(id)
}
