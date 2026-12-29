package com.beaconremote.host

import android.os.SystemClock
import android.util.Log
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.concurrent.thread
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener

/**
 * Stopped while the phone had no network: the session is over here at once, but the server still waits for the phone.
 * This tells it as soon as the network is back, so the viewer does not wait for somebody who said no. It carries nothing
 * but the goodbye, and gives up when the server would have ended the session by itself.
 */
internal object Farewell {
    private const val RETRY = 2_000L

    fun say(request: Request, until: Long) {
        thread(name = "farewell", isDaemon = true) {
            val done = AtomicBoolean(false)
            while (!done.get() && SystemClock.elapsedRealtime() < until) {
                val answered = CountDownLatch(1)
                val socket = Api.http.newWebSocket(
                    request,
                    object : WebSocketListener() {
                        override fun onOpen(webSocket: WebSocket, response: Response) {
                            done.set(webSocket.send("""{"type":"stop"}"""))
                            webSocket.close(1000, null)
                            Log.i("BeaconHost", "The server knows that sharing was stopped")
                            answered.countDown()
                        }

                        override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                            // An answer, even a no, means the session is over there too.
                            if (response != null) done.set(true)
                            answered.countDown()
                        }
                    },
                )
                if (!answered.await(10, TimeUnit.SECONDS)) socket.cancel()
                if (!done.get()) Thread.sleep(RETRY)
            }
        }
    }
}
