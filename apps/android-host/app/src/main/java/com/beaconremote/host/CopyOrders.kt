package com.beaconremote.host

import android.content.Context
import android.os.SystemClock
import java.nio.ByteBuffer
import java.util.concurrent.Executors
import java.util.concurrent.RejectedExecutionException
import org.webrtc.DataChannel

/** Where the owner's page orders and stops copies to this phone (ADR 0119). */
class CopyOrders(
    private val context: Context,
    private val channel: DataChannel,
    /** The owner's own page, over a live connection. */
    private val owner: () -> Boolean,
    /** That page may send files to this phone now. */
    private val files: () -> Boolean,
) : DataChannel.Observer {
    private val worker = Executors.newSingleThreadExecutor()

    fun start() = channel.registerObserver(this)

    fun close() {
        runCatching { channel.unregisterObserver() }
        worker.shutdownNow()
    }

    override fun onBufferedAmountChange(previous: Long) {}
    override fun onStateChange() {}

    override fun onMessage(buffer: DataChannel.Buffer) {
        if (buffer.binary || buffer.data.remaining() > MOST) return
        val message = String(ByteArray(buffer.data.remaining()).also { buffer.data.get(it) })
        try {
            worker.execute {
                runCatching {
                    // The page asks the moment the channel opens, which can be before the first lease.
                    val until = SystemClock.elapsedRealtime() + 5_000
                    while (!owner() && SystemClock.elapsedRealtime() < until) Thread.sleep(50)
                    val answer = if (owner()) Copies.answer(message, Identity(context), files()).toString() else NOT_YOURS
                    channel.send(DataChannel.Buffer(ByteBuffer.wrap(answer.toByteArray()), false))
                }
            }
        } catch (_: RejectedExecutionException) {
        }
    }

    private companion object {
        const val MOST = 16 * 1024
        const val NOT_YOURS = """{"type":"refused","reason":"not-permitted"}"""
    }
}
