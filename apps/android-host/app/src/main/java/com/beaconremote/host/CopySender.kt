package com.beaconremote.host

import java.io.IOException
import java.io.InputStream
import java.security.MessageDigest

/** One file the person picked on this phone, to go straight to another of their devices (ADR 0119). */
interface CopySource {
    val name: String
    val size: Long
    val modified: Long?

    /** Its bytes from the beginning. Opened again for every attempt. */
    fun open(): InputStream
}

/** The line broke while bytes were going: another attempt may carry on. */
class CopyLineGone : IOException("line gone")

/**
 * The sending side of the conversation, as `device_copy.rs` sends: the file's name and size, then its bytes from where the
 * other device is (if what it has is this file's beginning), then the SHA-256 of all of it. One thread; no connection
 * and no Android in here. [send] blocks while the line is full and throws [CopyLineGone] when it breaks.
 */
class CopySender(
    private val source: CopySource,
    private val say: (CopyWord) -> Unit,
    private val send: (ByteArray) -> Unit,
    private val progress: (Long) -> Unit,
    private val stopped: () -> Boolean,
) {
    private var poured = false

    fun start() = say(CopyWord.File(source.name, source.size, source.modified))

    /** What the other device said. Null while the copy goes on. */
    fun heard(reply: CopyReply): CopyEnd? = when (reply) {
        is CopyReply.Done -> CopyEnd.Done(reply.name)
        is CopyReply.No -> CopyEnd.Ended(if (reply.reason in KNOWN) reply.reason else "refused")
        is CopyReply.From -> if (poured) CopyEnd.Again else pour(reply.offset, reply.sha256)
        // A phone sends one file, never a folder.
        is CopyReply.Have -> CopyEnd.Again
    }

    private fun giveUp(reason: String): CopyEnd {
        runCatching { say(CopyWord.No(reason)) }
        return CopyEnd.Ended(reason)
    }

    private fun pour(offset: Long, theirs: String): CopyEnd? {
        poured = true
        val size = source.size
        val hash = MessageDigest.getInstance("SHA-256")
        var stream = try {
            source.open()
        } catch (_: IOException) {
            return giveUp("source")
        } catch (_: SecurityException) {
            return giveUp("source")
        }
        try {
            var at = 0L
            val buffer = ByteArray(CHUNK)
            // What the other device has counts only if it is this file's beginning.
            if (offset in 1..size) {
                while (at < offset) {
                    val read = stream.read(buffer, 0, minOf(CHUNK.toLong(), offset - at).toInt())
                    if (read < 0) break
                    hash.update(buffer, 0, read)
                    at += read
                }
                val same = at == offset && hex((hash.clone() as MessageDigest).digest()).equals(theirs, ignoreCase = true)
                if (!same) {
                    stream.close()
                    stream = source.open()
                    hash.reset()
                    at = 0
                    say(CopyWord.Fresh)
                }
            } else if (offset != 0L) {
                say(CopyWord.Fresh)
            }
            while (true) {
                if (stopped()) return giveUp("stopped")
                val read = stream.read(buffer)
                if (read < 0) break
                if (read == 0) continue
                if (at + read > size) return giveUp("changed")
                val bytes = buffer.copyOf(read)
                hash.update(bytes)
                try {
                    send(bytes)
                } catch (_: IOException) {
                    return CopyEnd.Again
                }
                at += read
                progress(at)
            }
            if (at != size) return giveUp("changed")
            say(CopyWord.End(hex(hash.digest())))
            return null
        } catch (_: CopyLineGone) {
            // A word that could not go is the line's doing, not the file's.
            return CopyEnd.Again
        } catch (_: IOException) {
            return giveUp("source")
        } finally {
            runCatching { stream.close() }
        }
    }

    companion object {
        const val CHUNK = 64 * 1024
        private val KNOWN = setOf("size", "name", "disk", "full", "changed", "damaged", "source", "stopped", "many")
        fun hex(bytes: ByteArray) = bytes.joinToString("") { "%02x".format(it) }
    }
}
