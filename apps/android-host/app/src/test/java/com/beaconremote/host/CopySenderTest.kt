package com.beaconremote.host

import java.io.ByteArrayInputStream
import java.io.IOException
import java.io.InputStream
import java.security.MessageDigest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** A file sent from this phone reaches another device's receiver whole, carries on after a cut, and ends cleanly. */
class CopySenderTest {
    private fun hex(digest: MessageDigest) = CopySender.hex(digest.digest())

    /** The receiving device's storage: keeps a running hash of what arrived, not the bytes, so 1 GB fits. */
    private class Shelf(val keep: Boolean = false) : CopyShelf {
        var hash: MessageDigest = MessageDigest.getInstance("SHA-256")
        var count = 0L
        var bytes = java.io.ByteArrayOutputStream()
        var full = false
        var shown: String? = null
        var discarded = false
        override val folderBytes = 0L

        val part = object : CopyShelf.Part {
            override val written get() = count
            override fun soFar() = CopySender.hex((hash.clone() as MessageDigest).digest())
            override fun write(bytes: ByteArray) {
                if (full) throw IOException("full")
                hash.update(bytes)
                count += bytes.size
                if (keep) this@Shelf.bytes.write(bytes)
            }
            override fun startOver() {
                hash = MessageDigest.getInstance("SHA-256")
                count = 0
                bytes = java.io.ByteArrayOutputStream()
            }
            override fun close() {}
        }

        override fun file(name: String, size: Long, modified: Long?) = part
        override fun folder(name: String, size: Long) = 0L
        override fun item(at: List<String>, size: Long, modified: Long?) = part
        override fun empty(at: List<String>) {}
        override fun itemKept(size: Long) {}
        override fun publish() = "arrived.bin".also { shown = it }
        override fun forget() {}
        override fun discard() { discarded = true }
    }

    /** Bytes made from their position, the same at every reading, with a running count of what was read. */
    private class Made(override val size: Long, private val seed: Long = 7, override val name: String = "video.mp4") : CopySource {
        override val modified: Long? = 1_700_000_000_000
        var opened = 0
        fun byteAt(at: Long): Byte = ((at * 2654435761L + seed) ushr 13).toByte()
        override fun open(): InputStream {
            opened++
            return object : InputStream() {
                var at = 0L
                override fun read() = if (at >= size) -1 else byteAt(at++).toInt() and 0xff
                override fun read(buffer: ByteArray, offset: Int, length: Int): Int {
                    if (at >= size) return -1
                    val count = minOf(length.toLong(), size - at).toInt()
                    for (index in 0 until count) buffer[offset + index] = byteAt(at + index)
                    at += count
                    return count
                }
            }
        }
        fun sha256(): String {
            val hash = MessageDigest.getInstance("SHA-256")
            open().use { stream ->
                val buffer = ByteArray(1 shl 20)
                while (true) {
                    val read = stream.read(buffer)
                    if (read < 0) break
                    hash.update(buffer, 0, read)
                }
            }
            return CopySender.hex(hash.digest())
        }
    }

    /**
     * One attempt over an imaginary line: words go through queues, one at a time, as the real line delivers them.
     * [cutAfter]: the line breaks once this many bytes went in this attempt.
     */
    private fun attempt(
        source: CopySource,
        shelf: Shelf,
        mark: Array<String?>,
        cutAfter: Long = Long.MAX_VALUE,
        stopAfter: Long = Long.MAX_VALUE,
        finished: String? = null,
    ): Pair<CopyEnd?, CopyEnd?> {
        val toReceiver = ArrayDeque<Any>()
        val toSender = ArrayDeque<CopyReply>()
        var sent = 0L
        var receiverEnd: CopyEnd? = null
        val receiver = CopyReceiver(shelf, mark[0], finished, { toSender += it }, { mark[0] = it }, { _, _ -> }, {}, {})
        fun deliver(word: Any) {
            receiverEnd = receiverEnd ?: when (word) {
                is CopyWord -> receiver.heard(word)
                is ByteArray -> receiver.bytes(word)
                else -> null
            }
        }
        val sender = CopySender(
            source,
            say = { toReceiver += it },
            send = { bytes ->
                if (sent + bytes.size > cutAfter) throw CopyLineGone()
                sent += bytes.size
                // In the order they went: words said before these bytes arrive first.
                while (toReceiver.isNotEmpty()) deliver(toReceiver.removeFirst())
                deliver(bytes)
            },
            progress = {},
            stopped = { sent >= stopAfter },
        )
        sender.start()
        var senderEnd: CopyEnd? = null
        while (senderEnd == null || receiverEnd == null) {
            val word = toReceiver.removeFirstOrNull()
            if (word != null) {
                deliver(word)
                continue
            }
            val reply = toSender.removeFirstOrNull()
            if (reply != null) {
                senderEnd = senderEnd ?: sender.heard(reply)
                continue
            }
            // Nothing more on the line: it broke, or both are through.
            receiver.rest()
            return senderEnd to receiverEnd
        }
        return senderEnd to receiverEnd
    }

    @Test
    fun aGigabyteArrivesWithTheSameSha256AfterACut() {
        val source = Made(1L shl 30)
        val shelf = Shelf()
        val mark = arrayOfNulls<String>(1)
        val (cut, _) = attempt(source, shelf, mark, cutAfter = 600L shl 20)
        assertEquals(CopyEnd.Again, cut)
        assertEquals(600L shl 20, shelf.count)
        // The next attempt carries on from there, and does not send the beginning again.
        val (sent, received) = attempt(source, shelf, mark)
        assertEquals(CopyEnd.Done("arrived.bin"), sent)
        assertEquals(CopyEnd.Done("arrived.bin"), received)
        assertEquals(1L shl 30, shelf.count)
        assertEquals(source.sha256(), hex(shelf.hash))
        assertEquals("arrived.bin", shelf.shown)
    }

    @Test
    fun aBeginningThatIsNotThisFilesIsSentAgainFromTheStart() {
        val shelf = Shelf(keep = true)
        val mark = arrayOfNulls<String>(1)
        val first = Made(300_000, seed = 1)
        attempt(first, shelf, mark, cutAfter = 100_000)
        // The same name and size, other bytes: the other device's part is not this file's beginning.
        val second = Made(300_000, seed = 2)
        val (sent, received) = attempt(second, shelf, mark)
        assertEquals(CopyEnd.Done("arrived.bin"), sent)
        assertEquals(CopyEnd.Done("arrived.bin"), received)
        val expected = ByteArray(300_000) { second.byteAt(it.toLong()) }
        assertTrue(expected.contentEquals(shelf.bytes.toByteArray()))
    }

    @Test
    fun aFileThatChangedSizeEndsTheCopyAndNothingIsShown() {
        val shelf = Shelf()
        val mark = arrayOfNulls<String>(1)
        attempt(Made(200_000), shelf, mark, cutAfter = 70_000)
        // It grew since: the other device remembers what it was, and the copy ends.
        val (_, received) = attempt(Made(250_000), shelf, mark)
        assertEquals(CopyEnd.Ended("changed"), received)
        assertEquals(null, shelf.shown)
        // A source that says one size and has fewer bytes ends the same way.
        val short = object : CopySource {
            override val name = "short.bin"
            override val size = 1_000L
            override val modified: Long? = null
            override fun open(): InputStream = ByteArrayInputStream(ByteArray(600))
        }
        val (sent, _) = attempt(short, Shelf(), arrayOfNulls(1))
        assertEquals(CopyEnd.Ended("changed"), sent)
    }

    @Test
    fun aFullDiskAndAStopEndBothSides() {
        val full = Shelf().also { it.full = true }
        val (sent, received) = attempt(Made(100_000), full, arrayOfNulls(1))
        assertEquals(CopyEnd.Ended("disk"), received)
        assertEquals(CopyEnd.Ended("disk"), sent)
        assertEquals(null, full.shown)

        val shelf = Shelf()
        val (stopped, told) = attempt(Made(500_000), shelf, arrayOfNulls(1), stopAfter = 128 * 1024)
        assertEquals(CopyEnd.Ended("stopped"), stopped)
        assertEquals(CopyEnd.Ended("stopped"), told)
        assertEquals(null, shelf.shown)
    }

    @Test
    fun aFileThatArrivedAlreadyIsNotSentAgain() {
        val source = Made(50_000)
        val (sent, _) = attempt(source, Shelf(), arrayOfNulls(1), finished = "before.bin")
        assertEquals(CopyEnd.Done("before.bin"), sent)
        assertEquals(0, source.opened)
    }

    @Test
    fun aSourceThatCannotBeReadEndsWithSource() {
        val broken = object : CopySource {
            override val name = "gone.bin"
            override val size = 10L
            override val modified: Long? = null
            override fun open(): InputStream = throw SecurityException("permission withdrawn")
        }
        val (sent, received) = attempt(broken, Shelf(), arrayOfNulls(1))
        assertEquals(CopyEnd.Ended("source"), sent)
        assertEquals(CopyEnd.Ended("source"), received)
        assertFalse(Shelf().discarded)
    }

    @Test
    fun aLineThatBreaksAtTheLastWordIsTriedAgainNotBlamedOnTheFile() {
        val source = Made(10_000)
        val sender = CopySender(
            source,
            say = { if (it is CopyWord.End) throw CopyLineGone() },
            send = {},
            progress = {},
            stopped = { false },
        )
        sender.start()
        assertEquals(CopyEnd.Again, sender.heard(CopyReply.From(0, "")))
    }
}
