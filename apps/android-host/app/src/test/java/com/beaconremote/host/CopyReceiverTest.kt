package com.beaconremote.host

import java.io.File
import java.io.IOException
import java.security.MessageDigest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class CopyReceiverTest {
    private fun hash(bytes: ByteArray) = MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }

    /** Outlives an attempt, as the phone's storage does. */
    private inner class Shelf : CopyShelf {
        val files = LinkedHashMap<String, ByteArray>()
        var done = 0L
        var shown = false
        var full = false
        override var folderBytes = 0L

        inner class Bytes(private val at: String) : CopyShelf.Part {
            private val now get() = files.getOrPut(at) { ByteArray(0) }
            override val written get() = now.size.toLong()
            override fun soFar() = hash(now)
            override fun write(bytes: ByteArray) {
                if (full) throw IOException("full")
                files[at] = now + bytes
            }
            override fun startOver() { files[at] = ByteArray(0) }
            override fun close() {}
        }

        override fun file(name: String, size: Long, modified: Long?) = Bytes(name)
        override fun folder(name: String, size: Long) = done
        override fun item(at: List<String>, size: Long, modified: Long?) = Bytes(at.joinToString("/"))
        override fun empty(at: List<String>) { done++ }
        override fun itemKept(size: Long) { done++; folderBytes += size }
        override fun publish(): String { shown = true; return "here" }
        override fun forget() {}
        override fun discard() {}
    }

    private val shelf = Shelf()
    private val said = ArrayList<CopyReply>()
    private var mark: String? = null
    private var kept: String? = null

    private fun attempt(finished: String? = null) =
        CopyReceiver(shelf, mark, finished, { said += it }, { mark = it }, { _, _ -> }, {}, { kept = it })

    @Test
    fun aFileCarriesOnAfterACutAndIsShownOnlyWhenItIsWhole() {
        val whole = "0123456789".toByteArray()
        attempt().run {
            assertNull(heard(CopyWord.File("a.txt", 10, null)))
            assertEquals(CopyReply.From(0, hash(ByteArray(0))), said.last())
            assertNull(bytes(whole.copyOf(4)))
            rest()
        }
        assertFalse(shelf.shown)
        attempt().run {
            assertNull(heard(CopyWord.File("a.txt", 10, null)))
            assertEquals(CopyReply.From(4, hash(whole.copyOf(4))), said.last())
            assertNull(bytes(whole.copyOfRange(4, 10)))
            assertEquals(CopyEnd.Done("here"), heard(CopyWord.End(hash(whole))))
        }
        assertEquals(CopyReply.Done("here"), said.last())
        assertEquals("here", kept)
        // A sender that did not hear so is told again, and nothing is copied twice.
        assertEquals(CopyEnd.Done("here"), attempt("here").heard(CopyWord.File("a.txt", 10, null)))
    }

    @Test
    fun whatIsDamagedTooLongChangedOrCannotBeWrittenEndsTheCopy() {
        fun ends(reason: String, steps: CopyReceiver.() -> CopyEnd?) {
            shelf.files.clear()
            mark = null
            assertEquals(CopyEnd.Ended(reason), attempt().steps())
            assertEquals(CopyReply.No(reason), said.last())
        }
        ends("damaged") { heard(CopyWord.File("a", 2, null)); bytes("xy".toByteArray()); heard(CopyWord.End(hash("xz".toByteArray()))) }
        ends("damaged") { heard(CopyWord.File("a", 2, null)); bytes("x".toByteArray()); heard(CopyWord.End(hash("x".toByteArray()))) }
        ends("damaged") { heard(CopyWord.File("a", 2, null)); bytes("xyz".toByteArray()) }
        ends("disk") { shelf.full = true; heard(CopyWord.File("a", 2, null)); bytes("xy".toByteArray()) }
        shelf.full = false
        ends("many") { heard(CopyWord.Folder("a", CopyReceiver.MOST_ITEMS + 1, 1)) }
        ends("size") { heard(CopyWord.Folder("a", 1, 5)); heard(CopyWord.Item(listOf("b"), 6, null)) }
        ends("name") { heard(CopyWord.Folder("a", 0, 5)); heard(CopyWord.Item(listOf("b"), 1, null)) }
        mark = "3"
        assertEquals(CopyEnd.Ended("changed"), attempt().heard(CopyWord.File("a", 2, null)))
        assertFalse(shelf.shown)
    }

    @Test
    fun aFolderCarriesOnAtTheFileItWasAt() {
        val (one, two) = "first".toByteArray() to "second".toByteArray()
        attempt().run {
            heard(CopyWord.Folder("trip", 3, 11))
            assertEquals(CopyReply.Have(0), said.last())
            heard(CopyWord.Item(listOf("1"), 5, null))
            assertEquals(CopyReply.From(0, hash(ByteArray(0))), said.last())
            bytes(one)
            assertNull(heard(CopyWord.End(hash(one))))
            val before = said.size
            heard(CopyWord.Item(listOf("in", "2"), 6, null))
            // Only the first one of an attempt is asked about.
            assertEquals(before, said.size)
            bytes(two.copyOf(2))
            rest()
        }
        attempt().run {
            heard(CopyWord.Folder("trip", 3, 11))
            assertEquals(CopyReply.Have(1), said.last())
            heard(CopyWord.Item(listOf("in", "2"), 6, null))
            assertEquals(CopyReply.From(2, hash(two.copyOf(2))), said.last())
            // The sender finds that this is not the file's beginning.
            heard(CopyWord.Fresh)
            bytes(two)
            heard(CopyWord.End(hash(two)))
            assertEquals(CopyEnd.Again, heard(CopyWord.Whole))
            heard(CopyWord.Item(listOf("empty"), null, null))
            assertEquals(CopyEnd.Done("here"), heard(CopyWord.Whole))
        }
        assertEquals(listOf("first", "second"), shelf.files.values.map { String(it) })
    }

    @Test
    fun theJournalSaysWhereItWasAlsoAfterASuddenEnd() {
        val file = File.createTempFile("journal", null)
        file.delete()
        CopyJournal(file).run {
            root("Trip photos (1)")
            begun("content://1", "a/1.jpg", 5)
            kept(5)
            empty()
            begun("content://2", "a/2 ü.jpg", 6)
        }
        file.appendText("kept\t6")
        CopyJournal(file).run {
            assertEquals("Trip photos (1)", root)
            assertEquals(2L to 5L, done to bytes)
            assertEquals("a/2 ü.jpg", open!!.path)
            gone("content://2")
            begun("content://3", "a/2 ü.jpg", 6)
            kept(6)
        }
        CopyJournal(file).run {
            assertEquals(3L to 11L, done to bytes)
            assertEquals(listOf("content://1", "content://3"), all)
            assertNull(open)
            delete()
        }
        assertFalse(file.exists())
    }

    @Test
    fun anOrderNamesAnotherDeviceAndItsKey() {
        val (link, other, me) = List(3) { java.util.UUID.randomUUID().toString() }
        val key = PeerProof.url(ByteArray(32) { 7 })
        assertTrue(CopyOrder.valid(link, other, key, me))
        assertFalse(CopyOrder.valid("../x", other, key, me))
        assertFalse(CopyOrder.valid(link.uppercase(), other, key, me))
        assertFalse(CopyOrder.valid(link, me, key, me))
        assertFalse(CopyOrder.valid(link, other, "short", me))
    }
}
