package com.beaconremote.host

/**
 * The started part of one file whose connection was lost, kept while the session goes on so the same file can carry on
 * from there. Anything else that is offered, and the end of the session, releases it.
 */
class KeptPart<T : Any>(private val release: (T) -> Unit) {
    private var part: T? = null
    private var name = ""
    private var size = 0L
    private var over = false

    @Synchronized
    fun keep(name: String, size: Long, part: T) {
        this.part?.let(release)
        this.part = null
        if (over) return release(part)
        this.name = name
        this.size = size
        this.part = part
    }

    /** The part of this very file, or null; a part of another file is released, since one file is copied at a time. */
    @Synchronized
    fun take(name: String, size: Long, fresh: Boolean): T? {
        val kept = part ?: return null
        part = null
        if (!fresh && name == this.name && size == this.size) return kept
        release(kept)
        return null
    }

    /** The session is over: nothing half-received stays. */
    @Synchronized
    fun end() {
        over = true
        part?.let(release)
        part = null
    }
}
