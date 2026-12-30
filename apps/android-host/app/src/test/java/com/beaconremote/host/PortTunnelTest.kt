package com.beaconremote.host

import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okio.ByteString
import okio.ByteString.Companion.toByteString
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PortTunnelTest {
    private val secret = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNO_-"
    private val site = "https://remote.example.com"
    private val client = OkHttpClient()
    private val here = InetAddress.getByName("127.0.0.1")

    @Test
    fun onlyAWholeLinkIsTaken() {
        val good = "beaconremote://tunnel?meet=40001-40002&secret=$secret&port=8080"
        assertEquals(TunnelLink(listOf(40001, 40002), secret, 8080), TunnelLink.parse(good))
        assertNotNull(TunnelLink.parse(good.replace("tunnel?", "tunnel/?")))
        for (bad in listOf(
            good.replace("tunnel", "pair"),
            good.replace("40001-40002", "80"),
            good.replace("40001-40002", "40001-40002-40003-40004-40005-40006"),
            good.replace(secret, "short"),
            good.replace("&port=8080", ""),
            "$good&more=1",
            "$good&port=1",
            good.replace("8080", "99999"),
        )) assertNull(bad, TunnelLink.parse(bad))
    }

    @Test
    fun aPageStaysInsideItsTunnel() {
        val page = TunnelPage.parse("beaconremote://tunnel?page=8099&secure=0")!!
        assertEquals("http://127.0.0.1:8099/", page.address)
        assertEquals("https://127.0.0.1:40443/", TunnelPage.parse("beaconremote://tunnel/?page=40443&secure=1")?.address)
        for (bad in listOf("page=80&secure=0", "page=70000&secure=0", "page=8099", "page=8099&secure=0&more=1", "page=8099&secure=2"))
            assertNull(bad, TunnelPage.parse("beaconremote://tunnel?$bad"))
        assertTrue(page.holds("http://127.0.0.1:8099/login?next=/"))
        for (outside in listOf("http://127.0.0.1:8100/", "http://127.0.0.1/", "http://127.0.0.1:8099@example.com/", "https://example.com/", "file:///data/x", "intent://x"))
            assertFalse(outside, page.holds(outside))
    }

    /** What the page hears; null is the end. */
    private inner class Page(meet: Int, path: String, origin: String?) : WebSocketListener() {
        val heard = LinkedBlockingQueue<List<Any>>()
        val socket: WebSocket = client.newWebSocket(
            Request.Builder().url("ws://127.0.0.1:$meet/$path").apply { origin?.let { header("Origin", it) } }.build(),
            this,
        )

        override fun onMessage(webSocket: WebSocket, text: String) { heard.add(listOf(text)) }
        override fun onMessage(webSocket: WebSocket, bytes: ByteString) { heard.add(listOf(bytes.toByteArray())) }
        override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) { heard.add(emptyList()) }
        override fun onClosed(webSocket: WebSocket, code: Int, reason: String) { heard.add(emptyList()) }

        fun next(): Any? = heard.poll(5, TimeUnit.SECONDS)?.firstOrNull()
        fun say(id: Int, kind: Int, bytes: ByteArray = ByteArray(0)) = socket.send(PortTunnel.frame(id, kind, bytes).toByteString())
    }

    private fun free() = ServerSocket(0, 1, here).use { it.localPort }

    @Test
    fun onlyTheRightPageOpensThePortAndItClosesWithThePage() {
        val meet = free()
        // The wished port is in use, so another one is taken.
        val taken = ServerSocket(0, 1, here)
        val tunnel = PortTunnel(TunnelLink(listOf(meet), secret, taken.localPort), setOf(site))
        val served = thread { tunnel.run {} }
        Thread.sleep(200)
        assertNull(Page(meet, secret, "https://evil.example").next())
        assertNull(Page(meet, secret, null).next())
        assertNull(Page(meet, "wrong", site).next())
        val page = Page(meet, secret, site)
        val port = Regex("""\{"type":"listening","port":(\d+)}""").matchEntire(page.next() as String)!!.groupValues[1].toInt()
        assertNotEquals(taken.localPort, port)

        val program = Socket(here, port)
        program.soTimeout = 5_000
        program.getOutputStream().write("question".toByteArray())
        assertArrayEquals(PortTunnel.frame(1, PortTunnel.OPEN), page.next() as ByteArray)
        assertArrayEquals(PortTunnel.frame(1, PortTunnel.DATA, "question".toByteArray()), page.next() as ByteArray)
        page.say(1, PortTunnel.DATA, "answer".toByteArray())
        page.say(1, PortTunnel.CLOSE, byteArrayOf(0))
        // What came before the end is still passed on.
        assertEquals("answer", program.getInputStream().readBytes().decodeToString())

        page.socket.cancel()
        served.join(5_000)
        assertFalse(served.isAlive)
        assertTrue(runCatching { Socket(here, port).close() }.isFailure)
        taken.close()
    }

    @Test
    fun aProgramNeverSendsMoreThanThePageTakesAndNothingIsLost() {
        val meet = free()
        val tunnel = PortTunnel(TunnelLink(listOf(meet), secret, 0), setOf(site))
        val served = thread { tunnel.run {} }
        Thread.sleep(200)
        val page = Page(meet, secret, site)
        val port = Regex("""\d+""").find(page.next() as String)!!.value.toInt()
        val sent = ByteArray(1_000_000) { (it / 7 % 251).toByte() }
        val program = Socket(here, port)
        thread { program.getOutputStream().write(sent); program.shutdownOutput() }
        page.next()
        val got = java.io.ByteArrayOutputStream()
        while (got.size() < PortTunnel.WINDOW) (page.next() as ByteArray).let { got.write(it, 5, it.size - 5) }
        assertEquals(PortTunnel.WINDOW, got.size())
        assertNull("it waits for the page", page.heard.poll(400, TimeUnit.MILLISECONDS))
        var allow = PortTunnel.WINDOW
        while (true) {
            page.say(1, PortTunnel.CREDIT, java.nio.ByteBuffer.allocate(4).putInt(allow).array())
            val message = page.next() as ByteArray
            if (message[4].toInt() == PortTunnel.END) break
            allow = message.size - 5
            got.write(message, 5, allow)
        }
        assertArrayEquals(sent, got.toByteArray())
        // The page's own end after the program's closes it for both.
        page.say(1, PortTunnel.END)
        assertArrayEquals(PortTunnel.frame(1, PortTunnel.CLOSE, byteArrayOf(0)), page.next() as ByteArray)
        assertEquals(-1, program.getInputStream().read())
        tunnel.close()
        served.join(5_000)
        assertFalse(served.isAlive)
    }
}
