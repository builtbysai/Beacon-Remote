package com.beaconremote.host

import java.io.IOException

/** Why a copy is over for good. The words are those the other device and the website know. */
class CopyRefused(val reason: String) : IOException(reason)

/** Where one copy collects until all of it is here. */
interface CopyShelf {
    interface Part {
        val written: Long

        /** The hash of what is here, without ending it. */
        fun soFar(): String
        fun write(bytes: ByteArray)
        fun startOver()
        fun close()
    }

    /** A single file: carries on where it was. */
    fun file(name: String, size: Long, modified: Long?): Part

    /** A folder: how many of its items are here already. */
    fun folder(name: String, size: Long): Long

    /** The bytes of those items. */
    val folderBytes: Long
    fun item(at: List<String>, size: Long, modified: Long?): Part
    fun empty(at: List<String>)

    /** The item last begun is here and intact. */
    fun itemKept(size: Long)

    /** Everything is here: it appears in Downloads, under this name. */
    fun publish(): String

    /** It is written down elsewhere that all is here. */
    fun forget()
    fun discard()
}

/** What the sending device says (ADR 0119, `device_copy.rs`). */
sealed class CopyWord {
    data class File(val name: String, val size: Long, val modified: Long?) : CopyWord()
    data class Folder(val name: String, val items: Long, val size: Long) : CopyWord()
    data class Item(val at: List<String>, val size: Long?, val modified: Long?) : CopyWord()
    object Whole : CopyWord()
    object Fresh : CopyWord()
    data class End(val sha256: String) : CopyWord()
    data class No(val reason: String) : CopyWord()
    object Unknown : CopyWord()
}

/** What this phone says to it. */
sealed class CopyReply {
    data class Have(val items: Long) : CopyReply()
    data class From(val offset: Long, val sha256: String) : CopyReply()
    data class Done(val name: String) : CopyReply()
    data class No(val reason: String) : CopyReply()
}

/** How an attempt ended. `Again`: another one may carry on. */
sealed class CopyEnd {
    data class Done(val name: String) : CopyEnd()
    data class Ended(val reason: String) : CopyEnd()
    object Again : CopyEnd()
}

/** The receiving side of the conversation. One thread; no connection and no Android in here. */
class CopyReceiver(
    private val shelf: CopyShelf,
    /** What it was when the copy began. */
    private var mark: String?,
    /** The name it got, when it had arrived already and only the other side does not know. */
    private val finished: String?,
    private val say: (CopyReply) -> Unit,
    private val marked: (String) -> Unit,
    private val named: (String, Long) -> Unit,
    private val progress: (Long) -> Unit,
    /** Everything is here. Said before the sender hears it: whatever happens to the line now, it is not copied twice. */
    private val kept: (String) -> Unit,
) {
    private var part: CopyShelf.Part? = null
    private var size = 0L
    private var folder = false
    private var items = 0L
    private var total = 0L
    private var done = 0L
    private var first = true

    fun heard(word: CopyWord): CopyEnd? =
        try {
            follow(word)
        } catch (refused: CopyRefused) {
            refuse(refused.reason)
        } catch (_: IOException) {
            refuse("disk")
        }

    fun bytes(bytes: ByteArray): CopyEnd? {
        val now = part ?: return CopyEnd.Again
        if (now.written + bytes.size > size) return refuse("damaged")
        return try {
            now.write(bytes)
            progress((if (folder) shelf.folderBytes else 0) + now.written)
            null
        } catch (refused: CopyRefused) {
            refuse(refused.reason)
        } catch (_: IOException) {
            refuse("disk")
        }
    }

    /** The line is gone; what is here stays. */
    fun rest() {
        runCatching { part?.close() }
        part = null
    }

    private fun refuse(reason: String): CopyEnd {
        rest()
        say(CopyReply.No(reason))
        return CopyEnd.Ended(reason)
    }

    private fun begin(name: String, now: String, bytes: Long): CopyEnd? {
        if (finished != null) {
            say(CopyReply.Done(finished))
            return CopyEnd.Done(finished)
        }
        if (mark != null && mark != now) return refuse("changed")
        named(name, bytes)
        return null
    }

    private fun remember(now: String) {
        if (mark == null) {
            mark = now
            marked(now)
        }
    }

    private fun arrived(): CopyEnd {
        val name = shelf.publish()
        kept(name)
        shelf.forget()
        say(CopyReply.Done(name))
        return CopyEnd.Done(name)
    }

    private fun follow(word: CopyWord): CopyEnd? {
        when (word) {
            is CopyWord.File -> {
                if (part != null || folder) return CopyEnd.Again
                val now = word.size.toString()
                begin(word.name, now, word.size)?.let { return it }
                val opened = shelf.file(word.name, word.size, word.modified)
                part = opened
                size = word.size
                remember(now)
                say(CopyReply.From(opened.written, opened.soFar()))
            }
            is CopyWord.Folder -> {
                if (part != null || folder) return CopyEnd.Again
                val now = "${word.items}-${word.size}"
                begin(word.name, now, word.size)?.let { return it }
                if (word.items !in 0..MOST_ITEMS) return refuse("many")
                done = shelf.folder(word.name, word.size)
                folder = true
                items = word.items
                total = word.size
                remember(now)
                say(CopyReply.Have(done))
            }
            is CopyWord.Item -> {
                if (part != null || !folder) return CopyEnd.Again
                if (done >= items || word.at.isEmpty() || word.at.size > MOST_LEVELS) return refuse("name")
                if (word.size == null) {
                    shelf.empty(word.at)
                    done++
                    return null
                }
                if (word.size < 0 || word.size > FileReceiver.MAX_FILE || shelf.folderBytes + word.size > total) return refuse("size")
                val opened = shelf.item(word.at, word.size, word.modified)
                part = opened
                size = word.size
                // Later ones cannot have begun: their bytes are on the way already.
                if (first) say(CopyReply.From(opened.written, opened.soFar())) else if (opened.written > 0) opened.startOver()
                first = false
            }
            CopyWord.Whole -> {
                if (part != null || !folder || done != items) return CopyEnd.Again
                return arrived()
            }
            CopyWord.Fresh -> (part ?: return CopyEnd.Again).startOver()
            is CopyWord.End -> {
                val whole = part ?: return CopyEnd.Again
                if (whole.written != size || !whole.soFar().equals(word.sha256, ignoreCase = true)) return refuse("damaged")
                whole.close()
                part = null
                if (!folder) return arrived()
                shelf.itemKept(size)
                done++
            }
            is CopyWord.No -> {
                rest()
                return CopyEnd.Ended(if (word.reason in KNOWN) word.reason else "refused")
            }
            CopyWord.Unknown -> return CopyEnd.Again
        }
        return null
    }

    companion object {
        const val MOST_ITEMS = 100_000L
        const val MOST_LEVELS = 32
        private val KNOWN = setOf("size", "name", "disk", "full", "changed", "damaged", "source", "stopped", "many")
    }
}
