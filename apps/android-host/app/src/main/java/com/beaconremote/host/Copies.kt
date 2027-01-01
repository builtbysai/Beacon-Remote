package com.beaconremote.host

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.os.PowerManager
import android.os.SystemClock
import android.util.Log
import androidx.core.app.NotificationCompat
import java.io.File
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Semaphore
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread
import okhttp3.Call
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONArray
import org.json.JSONObject

/** One copy to or from this phone, as it is remembered. */
data class CopyOrder(
    val link: String,
    val other: String,
    /** The other device's key, as that device said it itself over its own connection to the owner's page. */
    val otherKey: String,
    val until: Long,
    val mark: String? = null,
    val named: String? = null,
    val finished: String? = null,
    val ended: String? = null,
    /** This phone sends: the file the person picked here, once they have, and its size. */
    val sends: Boolean = false,
    val uri: String? = null,
    val size: Long? = null,
) {
    val over get() = finished != null || ended != null

    /** It waits for the person here to pick the file. */
    val choosing get() = sends && uri == null && !over

    fun json(): JSONObject = JSONObject().put("link", link).put("other", other).put("otherKey", otherKey).put("until", until)
        .put("mark", mark).put("named", named).put("finished", finished).put("ended", ended)
        .put("sends", sends).put("uri", uri).put("size", size)

    companion object {
        fun from(json: JSONObject): CopyOrder {
            fun text(name: String) = if (json.isNull(name)) null else json.getString(name)
            return CopyOrder(
                json.getString("link"), json.getString("other"), json.getString("otherKey"), json.getLong("until"),
                text("mark"), text("named"), text("finished"), text("ended"),
                json.optBoolean("sends", false), text("uri"), if (json.has("size") && !json.isNull("size")) json.getLong("size") else null,
            )
        }

        /** Whether an order from the owner's page can be one at all. */
        fun valid(link: String, other: String, otherKey: String, machine: String): Boolean {
            fun number(text: String) = runCatching { UUID.fromString(text).toString() == text }.getOrDefault(false)
            return number(link) && number(other) && other != machine && PeerProof.validKey(otherKey)
        }
    }
}

/**
 * Copies straight from another of the owner's devices to this phone (ADR 0119): keeps the orders, meets the other
 * device at the server, and makes one attempt after another until a copy is here or over. It works while the phone is
 * available. An order comes from the owner's page over a proven connection, never from the server.
 */
class Copies private constructor(private val context: Context, private val identity: Identity, private val binding: AccessBinding) {
    private class Entry(@Volatile var order: CopyOrder) {
        @Volatile var stop = false
        @Volatile var copying = false
        @Volatile var relayed = false
        @Volatile var sent = 0L
        @Volatile var size = 0L
        @Volatile var call: Call? = null
    }

    private enum class Went { DONE, ENDED, AGAIN, ALONE, ANEW }

    private val entries = ArrayList<Entry>()
    private val running = Semaphore(RUNNING)
    @Volatile private var cancelled = false
    private val file = File(context.filesDir, "copies.json")

    private val ready = CountDownLatch(1)

    private fun begin() {
        thread(name = "copies-begin") {
            // Whatever still runs from before must be through with the list and its files.
            followers.values.toList().forEach { it.join() }
            val saved = runCatching {
                val store = JSONObject(file.readText())
                val orders = store.getJSONArray("orders")
                if (store.getString("machine") != binding.machineId) emptyList()
                else (0 until orders.length()).map { CopyOrder.from(orders.getJSONObject(it)) }
            }.getOrDefault(emptyList()).filter { it.until > System.currentTimeMillis() }
            MediaShelf.tidy(context, saved.filter { !it.over }.map { it.link }.toSet(), saved.filter { it.finished != null }.map { it.link }.toSet())
            val known = saved.map(::Entry)
            synchronized(entries) { entries += known }
            ready.countDown()
            known.forEach(::start)
        }
    }

    private fun end() {
        cancelled = true
        synchronized(entries) { entries.toList() }.forEach { it.call?.cancel() }
        context.getSystemService(NotificationManager::class.java).cancel(NOTICE)
    }

    private fun keep() = synchronized(entries) {
        runCatching {
            val temporary = File(file.path + ".tmp")
            temporary.writeText(JSONObject().put("machine", binding.machineId).put("orders", JSONArray(entries.map { it.order.json() })).toString())
            check(temporary.renameTo(file))
        }.onFailure { Log.w(TAG, "The list of copies could not be saved", it) }
        Unit
    }

    private fun change(entry: Entry, change: (CopyOrder) -> CopyOrder) {
        synchronized(entries) { entry.order = change(entry.order) }
        keep()
    }

    /** Null when taken, or why not. [sends]: the person here picks the file to send. */
    private fun take(link: String, other: String, otherKey: String, sends: Boolean): String? {
        if (!identity.copies) return "copies-off"
        if (!CopyOrder.valid(link, other, otherKey, binding.machineId)) return "order"
        if (!ready.await(5, TimeUnit.SECONDS)) return "no-answer"
        val entry = synchronized(entries) {
            val now = System.currentTimeMillis()
            entries.removeAll { it.order.over && it.order.until <= now }
            while (entries.size >= SHOWN) entries.remove(entries.firstOrNull { it.order.over } ?: break)
            entries.firstOrNull { it.order.link == link }?.let {
                // Told twice, by two views of the same browser, it is still one copy.
                return if (it.order.other == other && it.order.otherKey == otherKey) null else "order"
            }
            if (entries.count { !it.order.over } >= WAITING) return "copies-full"
            Entry(CopyOrder(link, other, otherKey, now + LASTS_MS, sends = sends)).also { entries += it }
        }
        keep()
        if (sends) askToPick(link)
        start(entry)
        return null
    }

    /** The person here picked the file, or did not. */
    private fun pick(link: String, uri: String?, name: String?, size: Long?) {
        val entry = synchronized(entries) { entries.firstOrNull { it.order.link == link && it.order.choosing } } ?: return
        context.getSystemService(NotificationManager::class.java).cancel(PICK)
        if (uri == null || name == null || size == null) return stop(link)
        entry.size = size
        change(entry) { it.copy(uri = uri, named = name.take(120), size = size) }
    }

    /** Asks the person here to pick the file: an app in the background may not open a picker by itself. */
    private fun askToPick(link: String) {
        val manager = context.getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(NotificationChannel(CHANNEL, "Copies between your devices", NotificationManager.IMPORTANCE_LOW))
        val open = PendingIntent.getActivity(
            context, link.hashCode(), Intent(context, PickToSendActivity::class.java).putExtra(PickToSendActivity.EXTRA_LINK, link),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        manager.notify(
            PICK,
            NotificationCompat.Builder(context, CHANNEL)
                .setSmallIcon(R.drawable.ic_stat_beacon)
                .setContentTitle("Choose a file to send")
                .setContentText("It goes straight to your other device.")
                .setContentIntent(open)
                .setAutoCancel(true)
                .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
                .build(),
        )
    }

    /** What the picker allowed this app to read, given back once the copy is over. */
    private fun letGo(order: CopyOrder) {
        val uri = order.uri ?: return
        runCatching {
            context.contentResolver.releasePersistableUriPermission(android.net.Uri.parse(uri), Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
    }

    private fun stop(link: String) {
        synchronized(entries) {
            entries.removeAll { entry ->
                if (entry.order.link != link) return@removeAll false
                entry.stop = true
                entry.call?.cancel()
                entry.order.over
            }
        }
        keep()
    }

    private fun start(entry: Entry) {
        if (entry.order.ended != null) return
        val link = entry.order.link
        followers[link] = thread(name = "copy") {
            runCatching { follow(entry) }.onFailure { Log.w(TAG, "A copy stopped", it); CrashReports.note(context, it) }
            followers.remove(link, Thread.currentThread())
        }
    }

    /** One order, from now until it is over. */
    private fun follow(entry: Entry) {
        var rest = 2_000L
        var talk = DeviceTalk()
        while (!cancelled) {
            val order = entry.order
            if (order.ended != null) return
            val reason = when {
                entry.stop -> "stopped"
                System.currentTimeMillis() >= order.until -> "late"
                !identity.copies -> "off"
                else -> null
            }
            if (reason != null) {
                if (order.finished == null) {
                    over(entry, reason, if (order.sends) null else MediaShelf(context, order.link))
                }
                return
            }
            // Nothing to send until the person here has picked it.
            if (order.choosing) {
                Thread.sleep(500)
                continue
            }
            val began = SystemClock.elapsedRealtime()
            val went = attempt(entry, talk)
            if (went == Went.DONE && entry.order.sends) return
            if (went != Went.ALONE) talk = DeviceTalk(talk)
            when (went) {
                Went.ENDED -> return
                // It stays a while for a sender that did not hear so; this phone, when it sent it, heard so.
                Went.DONE, Went.ALONE, Went.ANEW -> rest = 2_000
                Went.AGAIN -> {
                    if (SystemClock.elapsedRealtime() - began > 60_000) rest = 2_000
                    val until = SystemClock.elapsedRealtime() + rest
                    while (SystemClock.elapsedRealtime() < until && !cancelled && !entry.stop) Thread.sleep(100)
                    rest = minOf(rest * 2, 30_000)
                }
            }
        }
    }

    private fun arrived(entry: Entry, name: String) {
        if (entry.order.finished != null) return
        change(entry) { it.copy(finished = name, until = System.currentTimeMillis() + ANSWERS_MS) }
        runCatching { Alerts.received(context, name, 1) }
        thread(name = "copy-end") { tellEnd(entry.order, true) }
    }

    private fun over(entry: Entry, reason: String, shelf: MediaShelf?) {
        // First, or a full phone could not even remember that it is over.
        shelf?.discard()
        change(entry) { it.copy(ended = reason) }
        letGo(entry.order)
        if (entry.order.choosing || entry.order.sends) context.getSystemService(NotificationManager::class.java).cancel(PICK)
        // The side that knows why tells: the sender when the file changed or could not be read, the receiver otherwise.
        // Nobody tells what somebody stopped.
        val senderKnows = reason in setOf("changed", "source")
        if (reason !in setOf("stopped", "off") && entry.order.sends == senderKnows) tellEnd(entry.order, false)
    }

    private fun sent(entry: Entry, name: String) {
        if (entry.order.finished != null) return
        change(entry) { it.copy(finished = name, until = System.currentTimeMillis() + ANSWERS_MS) }
        letGo(entry.order)
    }

    private fun tellEnd(order: CopyOrder, done: Boolean) {
        val (nonce, timestamp) = UUID.randomUUID().toString() to System.currentTimeMillis()
        runCatching {
            val body = JSONObject().put("version", 1).put("machineId", binding.machineId).put("timestamp", timestamp).put("nonce", nonce)
                .put("link", order.link).put("other", order.other).put("done", done)
                .put("signature", identity.sign(DeviceTalk.endText(binding.machineId, timestamp, nonce, order.link, order.other, done)))
            http.newCall(post("link/end", body)).execute().close()
        }
    }

    private fun post(path: String, body: JSONObject): Request {
        if (identity.accessBinding() != binding) throw java.io.IOException("Pairing changed")
        return Request.Builder().url("${binding.server}/api/agent/$path").post(body.toString().toRequestBody("application/json".toMediaType())).build()
    }

    private class Gone : Exception()

    /** Null when the server could not be asked. */
    private fun visit(entry: Entry, talk: DeviceTalk, wait: Long): DeviceMet? {
        val order = entry.order
        val say = talk.said.drop(talk.delivered).take(16)
        val (nonce, timestamp) = UUID.randomUUID().toString() to System.currentTimeMillis()
        return try {
            val body = JSONObject().put("version", 1).put("machineId", binding.machineId).put("timestamp", timestamp).put("nonce", nonce)
                .put("link", order.link).put("other", order.other).put("visit", talk.visit).put("said", talk.delivered)
                .put("say", JSONArray(say)).put("of", talk.of ?: JSONObject.NULL).put("heard", talk.heard).put("waitMillis", wait)
                .put("signature", identity.sign(DeviceTalk.text(binding.machineId, timestamp, nonce, order.link, order.other, talk, say)))
            val call = http.newCall(post("link", body))
            entry.call = call
            if (cancelled || entry.stop) return null
            call.execute().use { response ->
                if (response.code == 404) throw Gone()
                if (!response.isSuccessful) return null
                val met = JSONObject(response.body?.string() ?: return null)
                val messages = met.getJSONArray("messages")
                talk.delivered += say.size
                DeviceMet(
                    if (met.isNull("visit")) null else met.getString("visit"),
                    (0 until messages.length()).map { messages.getString(it) },
                    met.optJSONArray("iceServers") ?: JSONArray(),
                )
            }
        } catch (_: java.io.IOException) {
            null
        } catch (_: org.json.JSONException) {
            null
        } finally {
            entry.call = null
        }
    }

    private fun attempt(entry: Entry, talk: DeviceTalk): Went {
        try {
            // Waiting costs one held request.
            val met = visit(entry, talk, 10_000) ?: return Went.AGAIN
            if (!talk.meets(met.visit, met.messages.size)) return Went.ALONE
            if (!running.tryAcquire()) return Went.AGAIN
            // The phone would otherwise fall asleep in the middle of it.
            val awake = context.getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "beacon:copy")
            try {
                awake.acquire(6 * 3_600_000L)
                return run(entry, talk, met)
                    .also { Log.i(TAG, "Copy: attempt ended $it, stop=${entry.stop}, offline=$cancelled") }
            } finally {
                if (awake.isHeld) awake.release()
                entry.copying = false
                entry.relayed = false
                running.release()
                notice()
            }
        } catch (_: Gone) {
            over(entry, "removed", if (entry.order.sends) null else MediaShelf(context, entry.order.link))
            return Went.ENDED
        }
    }

    private fun run(entry: Entry, talk: DeviceTalk, met: DeviceMet): Went {
        val order = entry.order
        val shelf = if (order.sends) null else MediaShelf(context, order.link)
        val source = if (order.sends) {
            PickedSource(context, android.net.Uri.parse(checkNotNull(order.uri)), order.named ?: "File", checkNotNull(order.size))
        } else null
        if (source != null) entry.size = source.size
        val sending = source?.let {
            CopyAttempt.Sending(
                it,
                stopped = { entry.stop || !identity.copies || cancelled },
                progress = { at ->
                    entry.sent = at
                    entry.copying = true
                    notice()
                },
            )
        }
        val attempt = CopyAttempt(context, order.link, order.otherKey, identity::signBytes, met.iceServers, sending) { say ->
            CopyReceiver(
                checkNotNull(shelf), order.mark, order.finished, say,
                marked = { mark -> change(entry) { it.copy(mark = mark) } },
                named = { name, size ->
                    entry.size = size
                    entry.copying = true
                    if (entry.order.named != name) change(entry) { it.copy(named = name.take(120)) }
                    notice()
                },
                progress = {
                    entry.sent = it
                    notice()
                },
                kept = { arrived(entry, it) },
            )
        }
        var end: CopyEnd = CopyEnd.Again
        var stopped = false
        var anew = false
        try {
            talk.of = met.visit
            talk.heard = met.messages.size
            var over = attempt.hear(met.messages)
            var nextVisit = 0L
            while (over == null) {
                if (cancelled) return Went.AGAIN
                if (entry.stop || !identity.copies) {
                    stopped = true
                    end = CopyEnd.Ended(if (entry.stop) "stopped" else "off")
                    break
                }
                generateSequence { attempt.says.poll() }.forEach {
                    talk.said += it
                    nextVisit = 0
                }
                over = attempt.ended(100)
                entry.relayed = attempt.relayed
                if (over != null || SystemClock.elapsedRealtime() < nextVisit) continue
                val copying = attempt.copying
                val now = visit(entry, talk, if (copying) 0 else 300)
                if (now == null) {
                    // A server that is away does not disturb a copy that is going.
                    if (!copying && !entry.stop) break
                } else if (now.visit != talk.of) {
                    // The other side began again: whatever this attempt knows of it is worth nothing. Nobody there
                    // tells nothing while a copy is going: the server may have started again.
                    if ((now.visit != null || !copying) && !talk.adopts(now.visit)) {
                        anew = now.visit != null
                        break
                    }
                } else if (now.messages.isNotEmpty()) {
                    talk.heard += now.messages.size
                    over = attempt.hear(now.messages)
                }
                nextVisit = SystemClock.elapsedRealtime() + if (copying) 10_000 else 200
            }
            if (over != null) end = over
        } finally {
            attempt.close(end, stopped)
        }
        return when (val last = end) {
            is CopyEnd.Done -> {
                if (order.sends) sent(entry, last.name)
                Went.DONE
            }
            is CopyEnd.Ended -> {
                if (entry.order.finished != null) return Went.AGAIN
                over(entry, last.reason, shelf)
                Went.ENDED
            }
            CopyEnd.Again -> if (anew) Went.ANEW else Went.AGAIN
        }
    }

    private var noticed = 0L
    private var shown = false

    /** While something is being copied, the phone says so, with Stop beside it. */
    @Synchronized
    private fun notice() {
        val going = synchronized(entries) { entries.filter { it.copying } }
        val manager = context.getSystemService(NotificationManager::class.java)
        if (going.isEmpty() || cancelled) {
            if (shown) manager.cancel(NOTICE)
            shown = false
            return
        }
        val now = SystemClock.elapsedRealtime()
        if (shown && now - noticed < 1_000) return
        noticed = now
        shown = true
        val one = going.first()
        val name = one.order.named ?: "A file"
        manager.createNotificationChannel(NotificationChannel(CHANNEL, "Copies between your devices", NotificationManager.IMPORTANCE_LOW))
        val open = PendingIntent.getActivity(context, 0, Intent(context, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        val stop = PendingIntent.getService(
            context, 8, Intent(context, AvailabilityService::class.java).setAction(AvailabilityService.ACTION_STOP_COPIES), PendingIntent.FLAG_IMMUTABLE,
        )
        val (sent, size) = going.sumOf { it.sent } to going.sumOf { it.size }
        manager.notify(
            NOTICE,
            NotificationCompat.Builder(context, CHANNEL)
                .setSmallIcon(R.drawable.ic_stat_beacon)
                .setContentTitle(
                    when {
                        going.size > 1 -> "Copying ${going.size} files"
                        one.order.sends -> "Sending $name"
                        else -> "Receiving $name"
                    },
                )
                .setContentText(
                    when {
                        going.any { it.relayed } -> "Over the relay"
                        one.order.sends -> "To your other device"
                        else -> "From your other device"
                    },
                )
                .setProgress(1000, if (size > 0) (sent * 1000 / size).toInt() else 0, false)
                .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
                .setContentIntent(open)
                .addAction(0, "Stop", stop)
                .setOngoing(true)
                .setOnlyAlertOnce(true)
                .build(),
        )
    }

    private fun list(): JSONArray = JSONArray(synchronized(entries) { entries.toList() }.map { entry ->
        val order = entry.order
        JSONObject().put("link", order.link).put("sends", order.sends).put("other", order.other)
            .put(
                "state",
                when {
                    order.finished != null -> "done"
                    order.ended != null -> order.ended
                    order.choosing -> "choose"
                    entry.copying -> "copying"
                    else -> "waiting"
                },
            )
            .put("name", order.finished ?: order.named ?: "").put("sent", entry.sent).put("size", entry.size)
            .put("relayed", entry.copying && entry.relayed)
    })

    companion object {
        private const val TAG = "BeaconHost"
        private const val CHANNEL = "copies"
        private const val NOTICE = 8
        private const val PICK = 9
        private const val RUNNING = 4
        private const val WAITING = 32
        private const val SHOWN = 64
        private const val LASTS_MS = 24 * 3_600_000L
        private const val ANSWERS_MS = 10 * 60_000L

        private val http = Api.http.newBuilder().callTimeout(20, TimeUnit.SECONDS).build()
        private val followers = ConcurrentHashMap<String, Thread>()
        @Volatile private var active: Copies? = null

        /** Carries on with the orders of this pairing. */
        @Synchronized
        fun watch(context: Context, identity: Identity, binding: AccessBinding) {
            if (!FileReceiver.supported || active?.binding == binding) return
            leave()
            active = Copies(context.applicationContext, identity, binding).also { it.begin() }
        }

        /** The phone is not available now. What is not done waits. */
        @Synchronized
        fun leave() {
            active?.end()
            active = null
        }

        fun going(): Int = active?.let { here -> synchronized(here.entries) { here.entries.count { !it.order.over } } } ?: 0

        fun picked(link: String, uri: String, name: String, size: Long) = active?.pick(link, uri, name, size)

        fun notPicked(link: String) = active?.pick(link, null, null, null)

        fun stopAll() {
            val here = active ?: return
            synchronized(here.entries) { here.entries.filter { !it.order.over }.map { it.order.link } }.forEach(here::stop)
        }

        /** The answer to the owner's page. [files]: it may send files to this phone now. */
        fun answer(message: String, identity: Identity, files: Boolean): JSONObject {
            fun refused(reason: String) = JSONObject().put("type", "refused").put("reason", reason)
            val ask = runCatching { JSONObject(message) }.getOrNull() ?: return refused("invalid")
            val here = active
            when (ask.optString("op")) {
                "copies" -> {}
                "copy-stop" -> here?.stop(ask.optString("link"))
                "copy" -> {
                    // A phone has no folder to send from or to choose in: what it sends, the person here picks.
                    val sends = ask.optBoolean("sends", true)
                    if (ask.has("path") || (sends && !ask.optBoolean("pick", false))) return refused("no-folder")
                    if (!files) return refused("files-first")
                    if (here == null) return refused("copies-off")
                    here.take(ask.optString("link"), ask.optString("other"), ask.optString("otherKey"), sends)?.let { return refused(it) }
                }
                else -> return refused("no-folder")
            }
            return JSONObject().put("type", "copies").put("on", here != null && identity.copies).put("machine", identity.machineId)
                .put("key", identity.publicKey()).put("copies", here?.list() ?: JSONArray()).put("picks", here != null)
        }
    }
}
