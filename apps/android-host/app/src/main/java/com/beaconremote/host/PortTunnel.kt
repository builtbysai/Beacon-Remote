package com.beaconremote.host

import java.io.DataInputStream
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.SocketTimeoutException
import java.nio.ByteBuffer
import java.security.MessageDigest
import java.util.Base64
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.Semaphore
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread

/** What the page asks for with its link (ADR 0082): where it looks for this app, its one-time secret, the port it would like. */
data class TunnelLink(val meet: List<Int>, val secret: String, val port: Int) {
    companion object {
        fun parse(text: String): TunnelLink? {
            val query = listOf("beaconremote://tunnel?", "beaconremote://tunnel/?").firstOrNull { text.startsWith(it) } ?: return null
            if (text.length > 300) return null
            val parts = text.removePrefix(query).split('&').map { it.split('=', limit = 2) }
            if (parts.any { it.size != 2 } || parts.map { it[0] }.sorted() != listOf("meet", "port", "secret")) return null
            val of = parts.associate { it[0] to it[1] }
            val meet = of.getValue("meet").split('-').map { it.toIntOrNull()?.takeIf { port -> port in 1024..65535 } ?: return null }
            val port = of.getValue("port").toIntOrNull()?.takeIf { it in 0..65535 } ?: return null
            val secret = of.getValue("secret")
            if (meet.size > 5 || !Regex("[A-Za-z0-9_-]{43}").matches(secret)) return null
            return TunnelLink(meet, secret, port)
        }
    }
}

/**
 * A tunnel's end on the phone in front (ADR 0082), as `tunnel_client.rs` is on a PC. It waits on 127.0.0.1 for the page
 * that made the link, and only once that page has shown the secret from the right site does it open the port, on
 * 127.0.0.1 too. It ends with the page's connection. The messages are described in `port_wire.rs`.
 */
class PortTunnel(private val link: TunnelLink, private val sites: Set<String>, private val pageWait: Long = 120_000) {
    @Volatile private var ended = false
    @Volatile private var meeting: ServerSocket? = null
    @Volatile private var listener: ServerSocket? = null
    @Volatile private var page: Page? = null
    private val connections = ConcurrentHashMap<Int, Connection>()

    /** Every connection whose socket is still open, also one that only passes on the rest. */
    private val sockets: MutableSet<Connection> = ConcurrentHashMap.newKeySet()

    /** Runs until the page goes away, nobody came, or [close]. `opened` gets the port. */
    fun run(opened: (Int) -> Unit) {
        var accepting: Thread? = null
        try {
            val page = meet() ?: return
            this.page = page
            val listener = listOf(link.port).filter { it >= 1024 }.plus(0).firstNotNullOfOrNull(::listen) ?: return
            this.listener = listener
            if (ended) return
            page.text("""{"type":"listening","port":${listener.localPort}}""")
            opened(listener.localPort)
            accepting = thread(name = "tunnel-accept") { accept(listener, page) }
            while (true) take(page, page.message() ?: return)
        } catch (_: IOException) {
        } finally {
            close()
            // Until it has noticed, the system still answers on the port.
            accepting?.join(1_000)
        }
    }

    fun close() {
        ended = true
        for (open in listOf(meeting, listener, page)) runCatching { open?.close() }
        for (connection in sockets.toList()) connection.drop()
        connections.clear()
    }

    private fun listen(port: Int): ServerSocket? {
        val socket = ServerSocket()
        return runCatching {
            // One left by the tunnel before does not keep the port.
            socket.reuseAddress = true
            socket.bind(InetSocketAddress(HERE, port))
            socket
        }.getOrElse {
            runCatching { socket.close() }
            null
        }
    }

    /** The page that made the link, once: then the secret is spent. */
    private fun meet(): Page? {
        val meeting = link.meet.firstNotNullOfOrNull(::listen) ?: return null
        this.meeting = meeting
        val until = now() + pageWait
        meeting.use {
            while (!ended) {
                val left = until - now()
                if (left <= 0) return null
                meeting.soTimeout = left.toInt()
                val socket = try {
                    meeting.accept()
                } catch (_: SocketTimeoutException) {
                    return null
                }
                runCatching { Page.greet(socket, link.secret, sites) }.getOrNull()?.let { return it }
                runCatching { socket.close() }
            }
        }
        return null
    }

    private fun accept(listener: ServerSocket, page: Page) {
        var next = 0
        while (!ended) {
            val socket = try {
                listener.accept()
            } catch (_: IOException) {
                return
            }
            // The page keeps the highest byte for itself, to tell several tunnels apart.
            next = (next + 1) and 0xffffff
            if (sockets.size >= CONNECTIONS || connections.containsKey(next)) {
                runCatching { socket.close() }
                continue
            }
            val connection = Connection(next, socket, page)
            sockets.add(connection)
            connections[next] = connection
            if (ended) {
                connection.drop()
                return
            }
            if (runCatching { page.binary(frame(next, OPEN)) }.isFailure) return
            connection.start()
        }
    }

    private fun take(page: Page, message: ByteArray) {
        if (message.size < 5) return
        val head = ByteBuffer.wrap(message)
        val id = head.int
        val kind = head.get().toInt()
        val connection = connections[id] ?: return
        when (kind) {
            DATA -> {
                val bytes = message.copyOfRange(5, message.size)
                // More than was allowed, or after its own end: not a peer that keeps to the rules.
                if (!connection.give(bytes)) {
                    connections.remove(id)
                    connection.drop()
                    page.binary(frame(id, CLOSE, byteArrayOf(0)))
                }
            }
            CREDIT -> if (head.remaining() == 4) connection.allow(head.int)
            END -> connection.give(null)
            CLOSE -> {
                connections.remove(id)
                connection.finish()
            }
        }
    }

    /** One program's connection to the port. */
    private inner class Connection(private val id: Int, private val socket: Socket, private val page: Page) {
        /** What the page sent, for the socket; an empty one is its end. */
        private val waiting = LinkedBlockingQueue<Array<ByteArray>>()
        private val queued = AtomicInteger()
        private val credit = Semaphore(WINDOW)
        private val ways = AtomicInteger(2)
        @Volatile private var over = false
        /** The other end closed: what it sent before is still passed on. */
        @Volatile private var last = false
        @Volatile private var written = false

        fun start() {
            socket.tcpNoDelay = true
            thread(name = "tunnel-read") { way { read() } }
            thread(name = "tunnel-write") { way { write() } }
        }

        fun give(bytes: ByteArray?): Boolean {
            if (over) return bytes == null
            if (bytes == null) {
                over = true
                waiting.add(emptyArray())
                return true
            }
            if (queued.addAndGet(bytes.size) > WINDOW) return false
            waiting.add(arrayOf(bytes))
            return true
        }

        fun allow(bytes: Int) {
            val room = WINDOW - credit.availablePermits()
            if (bytes > 0 && room > 0) credit.release(minOf(bytes, room))
        }

        fun finish() {
            last = true
            if (written) drop() else give(null)
        }

        fun drop() {
            runCatching { socket.close() }
            sockets.remove(this)
            over = true
            waiting.add(emptyArray())
            credit.release(1)
        }

        /** Runs one way. One that broke ends the other too; one that simply ended does not. */
        private fun way(carry: () -> Boolean) {
            val fine = runCatching(carry).getOrDefault(false)
            val left = ways.decrementAndGet()
            if (fine && left > 0) return
            drop()
            if (connections.remove(id, this)) runCatching { page.binary(frame(id, CLOSE, byteArrayOf(0))) }
        }

        private fun read(): Boolean {
            val from = socket.getInputStream()
            val buffer = ByteArray(CHUNK)
            while (true) {
                credit.acquire()
                val more = minOf(credit.availablePermits(), CHUNK - 1)
                val allowed = 1 + if (more > 0 && credit.tryAcquire(more)) more else 0
                val length = from.read(buffer, 0, allowed)
                if (length < 0) {
                    page.binary(frame(id, END))
                    return true
                }
                credit.release(allowed - length)
                page.binary(frame(id, DATA, buffer, length))
            }
        }

        private fun write(): Boolean {
            val to = socket.getOutputStream()
            while (true) {
                val bytes = waiting.take().firstOrNull() ?: break
                to.write(bytes)
                queued.addAndGet(-bytes.size)
                page.binary(frame(id, CREDIT, ByteBuffer.allocate(4).putInt(bytes.size).array()))
            }
            socket.shutdownOutput()
            written = true
            return !last
        }
    }

    /** The page's WebSocket. The browser itself says which site the page is from; a page cannot change that. */
    private class Page(private val socket: Socket, private val from: DataInputStream, private val to: OutputStream) : java.io.Closeable {
        override fun close() = socket.close()

        fun text(text: String) = send(1, text.toByteArray())

        fun binary(bytes: ByteArray) = send(2, bytes)

        @Synchronized
        private fun send(kind: Int, bytes: ByteArray) {
            val head = ByteBuffer.allocate(10).put((0x80 or kind).toByte())
            if (bytes.size < 126) head.put(bytes.size.toByte())
            else if (bytes.size < 65536) head.put(126).putShort(bytes.size.toShort())
            else head.put(127).putLong(bytes.size.toLong())
            to.write(head.array().copyOf(head.position()) + bytes)
            to.flush()
        }

        /** The next binary message; null when the page has gone. */
        fun message(): ByteArray? {
            var whole = ByteArray(0)
            var kind = 0
            while (true) {
                val first = from.read()
                if (first < 0) return null
                val second = from.readUnsignedByte()
                var size = (second and 0x7f).toLong()
                if (size == 126L) size = from.readUnsignedShort().toLong() else if (size == 127L) size = from.readLong()
                // A browser always masks, and no message of a tunnel is near this long.
                if (second and 0x80 == 0 || first and 0x70 != 0 || size !in 0..MESSAGE || whole.size + size > MESSAGE) return null
                val mask = ByteArray(4).also(from::readFully)
                val part = ByteArray(size.toInt()).also(from::readFully)
                for (at in part.indices) part[at] = (part[at].toInt() xor mask[at and 3].toInt()).toByte()
                when (val code = first and 0x0f) {
                    8 -> return null
                    9 -> send(10, part)
                    10 -> {}
                    0, 1, 2 -> {
                        if (code != 0) kind = code
                        whole += part
                        if (first and 0x80 != 0) {
                            if (kind == 2) return whole
                            whole = ByteArray(0)
                        }
                    }
                    else -> return null
                }
            }
        }

        companion object {
            fun greet(socket: Socket, secret: String, sites: Set<String>): Page? {
                val from = socket.getInputStream()
                val until = now() + HANDSHAKE_WAIT
                val lines = head(socket, from, until) ?: return null
                val asked = lines.first().split(' ')
                val headers = lines.drop(1).mapNotNull { line ->
                    line.split(':', limit = 2).takeIf { it.size == 2 }?.let { it[0].trim().lowercase() to it[1].trim() }
                }.groupBy({ it.first }, { it.second })
                val key = headers["sec-websocket-key"]?.singleOrNull()
                val ours = asked.size == 3 && asked[0] == "GET" &&
                    MessageDigest.isEqual(asked[1].toByteArray(), "/$secret".toByteArray()) &&
                    headers["origin"]?.singleOrNull() in sites &&
                    headers["upgrade"]?.singleOrNull().equals("websocket", ignoreCase = true) && key != null
                val to = socket.getOutputStream()
                if (!ours) {
                    to.write("HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".toByteArray())
                    return null
                }
                val sum = MessageDigest.getInstance("SHA-1").digest("${key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11".toByteArray())
                to.write(
                    ("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n" +
                        "Sec-WebSocket-Accept: ${Base64.getEncoder().encodeToString(sum)}\r\n\r\n").toByteArray(),
                )
                socket.soTimeout = 0
                socket.tcpNoDelay = true
                return Page(socket, DataInputStream(from.buffered(64 * 1024)), to)
            }

            /** The request's lines, read a byte at a time so that nothing after them is taken. */
            private fun head(socket: Socket, from: InputStream, until: Long): List<String>? {
                val text = StringBuilder()
                while (!text.endsWith("\r\n\r\n")) {
                    val left = until - now()
                    if (left <= 0 || text.length > 16 * 1024) return null
                    socket.soTimeout = left.toInt()
                    val next = from.read()
                    if (next < 0) return null
                    text.append(next.toChar())
                }
                return text.trimEnd().split("\r\n")
            }
        }
    }

    companion object {
        const val OPEN = 1
        const val DATA = 2
        const val CREDIT = 3
        const val END = 4
        const val CLOSE = 5
        const val WINDOW = 256 * 1024
        private const val CHUNK = 16 * 1024
        private const val CONNECTIONS = 32
        private const val MESSAGE = 64L * 1024
        private const val HANDSHAKE_WAIT = 5_000L
        private val HERE: InetAddress = InetAddress.getByAddress(byteArrayOf(127, 0, 0, 1))

        private fun now() = System.nanoTime() / 1_000_000

        fun frame(id: Int, kind: Int, payload: ByteArray = ByteArray(0), length: Int = payload.size): ByteArray =
            ByteBuffer.allocate(5 + length).putInt(id).put(kind.toByte()).put(payload, 0, length).array()
    }
}
