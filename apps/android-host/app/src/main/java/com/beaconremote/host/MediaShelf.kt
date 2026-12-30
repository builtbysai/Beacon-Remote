package com.beaconremote.host

import android.annotation.TargetApi
import android.content.ContentValues
import android.content.Context
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.os.ParcelFileDescriptor
import android.os.StatFs
import android.provider.MediaStore
import android.system.ErrnoException
import android.system.OsConstants
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.io.IOException
import java.net.URLDecoder
import java.net.URLEncoder
import java.security.MessageDigest

/**
 * What of a copy is here already, one line each, so that it carries on after the app was stopped. Only this app reads
 * it. A line cut short by a sudden end does not count.
 */
class CopyJournal(private val file: File) {
    class Item(val uri: String, val path: String, val size: Long)

    val all = ArrayList<String>()
    var root: String? = null
        private set
    var done = 0L
        private set
    var bytes = 0L
        private set

    /** Begun, and not whole yet. */
    var open: Item? = null
        private set

    init {
        if (file.isFile) {
            val text = file.readText()
            text.substring(0, text.lastIndexOf('\n') + 1).lineSequence().filter { it.isNotEmpty() }.forEach { apply(it.split('\t')) }
            // Without its cut end the next line would be lost with it.
            if (!text.endsWith('\n')) file.writeText(text.substring(0, text.lastIndexOf('\n') + 1))
        }
    }

    private fun apply(words: List<String>) {
        when (words[0]) {
            "root" -> root = URLDecoder.decode(words[1], "UTF-8")
            "new" -> {
                all += words[1]
                open = Item(words[1], URLDecoder.decode(words[3], "UTF-8"), words[2].toLong())
            }
            "gone" -> {
                all -= words[1]
                open = null
            }
            "kept" -> {
                done++
                bytes += words[1].toLong()
                open = null
            }
            "empty" -> done++
        }
    }

    private fun add(vararg words: String) {
        file.parentFile?.mkdirs()
        FileOutputStream(file, true).use { it.write((words.joinToString("\t") + "\n").toByteArray()) }
        apply(words.toList())
    }

    fun root(name: String) = add("root", URLEncoder.encode(name, "UTF-8"))
    fun begun(uri: String, path: String, size: Long) = add("new", uri, size.toString(), URLEncoder.encode(path, "UTF-8"))
    fun gone(uri: String) = add("gone", uri)
    fun kept(size: Long) = add("kept", size.toString())
    fun empty() = add("empty")
    fun delete() {
        file.delete()
    }
}

/**
 * A copy in Downloads › Beacon Remote. Until it is whole, Android shows its files to nobody. It replaces nothing: a
 * file or folder of the same name stays, and the new one gets a number.
 * Copies are only offered where `FileReceiver.supported` says that Android can do this.
 */
@TargetApi(Build.VERSION_CODES.Q)
class MediaShelf(private val context: Context, link: String) : CopyShelf {
    private val resolver = context.contentResolver
    private val journal = CopyJournal(File(folder(context), link))

    override val folderBytes get() = journal.bytes

    override fun file(name: String, size: Long, modified: Long?): CopyShelf.Part {
        if (size < 0 || size > FileReceiver.MAX_FILE) throw CopyRefused("size")
        return open(BASE, clean(name), size) { room(size) }
    }

    override fun folder(name: String, size: Long): Long {
        if (journal.root == null) {
            room(size)
            journal.root(free(clean(name)))
        }
        return journal.done
    }

    override fun item(at: List<String>, size: Long, modified: Long?): CopyShelf.Part {
        val names = at.map(::clean)
        val under = (listOf(journal.root ?: throw IOException("No folder")) + names.dropLast(1)).joinToString("/")
        return open("$BASE/$under", names.last(), size) {}
    }

    /** Android has no empty folders here: they are left out. */
    override fun empty(at: List<String>) = journal.empty()

    override fun itemKept(size: Long) = journal.kept(size)

    private fun clean(name: String): String {
        if (name.contains('/') || name == "." || name == "..") throw CopyRefused("name")
        return FileReceiver.safeName(name) ?: throw CopyRefused("name")
    }

    private fun room(size: Long) {
        val free = runCatching { StatFs(Environment.getExternalStorageDirectory().path).availableBytes }.getOrNull() ?: return
        if (free < size + SPARE) throw CopyRefused("full")
    }

    /** The part of an earlier attempt if it is this very file, or a new one. */
    private fun open(folder: String, name: String, size: Long, before: () -> Unit): CopyShelf.Part {
        val path = "$folder/$name"
        journal.open?.let { known ->
            if (known.path == path && known.size == size) {
                runCatching { MediaPart(Uri.parse(known.uri), size) }.getOrNull()?.let { return it }
            }
            runCatching { resolver.delete(Uri.parse(known.uri), null, null) }
            journal.gone(known.uri)
        }
        before()
        val values = ContentValues().apply {
            put(MediaStore.Downloads.DISPLAY_NAME, name)
            put(MediaStore.Downloads.RELATIVE_PATH, folder)
            put(MediaStore.Downloads.IS_PENDING, 1)
        }
        val uri = runCatching { resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values) }.getOrNull()
            ?: throw IOException("Not accepted")
        journal.begun(uri.toString(), path, size)
        return MediaPart(uri, size)
    }

    /** A folder name nothing here uses yet, also not another copy that is still arriving. */
    private fun free(name: String): String {
        val taken = { wanted: String ->
            File(Environment.getExternalStorageDirectory(), "$BASE/$wanted").exists() || holdsAnything("$BASE/$wanted/")
        }
        return generateSequence(0) { it + 1 }.map { if (it == 0) name else "$name ($it)" }.first { !taken(it) }
    }

    @Suppress("DEPRECATION")
    private fun holdsAnything(path: String): Boolean {
        val exact = path.replace("\\", "\\\\").replace("%", "\\%").replace("_", "\\_")
        return resolver.query(
            MediaStore.setIncludePending(MediaStore.Downloads.EXTERNAL_CONTENT_URI),
            arrayOf(MediaStore.Downloads._ID),
            "${MediaStore.Downloads.RELATIVE_PATH} LIKE ? ESCAPE '\\'",
            arrayOf("$exact%"),
            null,
        )?.use { it.moveToFirst() } ?: false
    }

    override fun publish(): String {
        val shown = ContentValues().apply { put(MediaStore.Downloads.IS_PENDING, 0) }
        for (uri in journal.all) if (resolver.update(Uri.parse(uri), shown, null, null) != 1) throw IOException("Not shown")
        val root = journal.root
        val name = root ?: resolver.query(Uri.parse(journal.all.last()), arrayOf(MediaStore.Downloads.DISPLAY_NAME), null, null, null)
            ?.use { if (it.moveToFirst()) it.getString(0) else null } ?: "File"
        return name
    }

    override fun forget() = journal.delete()

    override fun discard() {
        for (uri in journal.all) runCatching { resolver.delete(Uri.parse(uri), null, null) }
        // Android leaves the empty folders behind. One that holds anything is not deleted by this.
        journal.root?.let { root ->
            runCatching {
                File(Environment.getExternalStorageDirectory(), "$BASE/$root").walkBottomUp().forEach { if (it.isDirectory) it.delete() }
            }
        }
        journal.delete()
    }

    private inner class MediaPart(private val uri: Uri, size: Long) : CopyShelf.Part {
        private val file: ParcelFileDescriptor = resolver.openFileDescriptor(uri, "rw") ?: throw IOException("Not there")
        private val out = FileOutputStream(file.fileDescriptor)
        private var digest = MessageDigest.getInstance("SHA-256")
        override var written = 0L
            private set

        init {
            try {
                if (file.statSize > size) startOver()
                // Read through the same descriptor: writing carries on where reading ends.
                val before = FileInputStream(file.fileDescriptor)
                val buffer = ByteArray(1 shl 18)
                while (true) {
                    val count = before.read(buffer)
                    if (count <= 0) break
                    digest.update(buffer, 0, count)
                    written += count
                }
            } catch (failed: IOException) {
                file.close()
                throw failed
            }
        }

        override fun soFar() = (digest.clone() as MessageDigest).digest().joinToString("") { "%02x".format(it) }

        override fun write(bytes: ByteArray) {
            try {
                out.write(bytes)
            } catch (failed: IOException) {
                // Something else took the room meanwhile.
                throw if ((failed.cause as? ErrnoException)?.errno == OsConstants.ENOSPC) CopyRefused("full") else failed
            }
            digest.update(bytes)
            written += bytes.size
        }

        override fun startOver() {
            out.channel.truncate(0)
            out.channel.position(0)
            digest = MessageDigest.getInstance("SHA-256")
            written = 0
        }

        override fun close() = file.close()
    }

    companion object {
        /** A phone without any room left does not work well. */
        private const val SPARE = 200L * 1024 * 1024
        private val BASE = "${Environment.DIRECTORY_DOWNLOADS}/Beacon Remote"
        private fun folder(context: Context) = File(context.filesDir, "copies")

        /**
         * Takes away what belongs to no copy that goes on: the phone was paired again, or the app ended at a bad moment.
         * What had arrived whole stays.
         */
        fun tidy(context: Context, going: Set<String>, arrived: Set<String>) {
            for (link in folder(context).list().orEmpty()) {
                if (link in arrived) MediaShelf(context, link).forget() else if (link !in going) MediaShelf(context, link).discard()
            }
        }
    }
}
