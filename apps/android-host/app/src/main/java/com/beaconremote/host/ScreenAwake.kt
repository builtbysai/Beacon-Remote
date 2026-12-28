package com.beaconremote.host

import android.content.Context
import android.os.PowerManager

/**
 * Keeps the screen on for somebody who is using this phone from afar, and turns it on when they arrive or press. Android
 * darkens a lock screen after seconds, and a dark screen has no picture to send. Left alone for a while, it goes dark as
 * always. The lock itself is untouched.
 */
internal class ScreenAwake(context: Context) {
    private val power = context.getSystemService(PowerManager::class.java)

    // The only kind that can also turn the screen on; its successor belongs to a window, and here there is none.
    @Suppress("DEPRECATION")
    private val hold = power.newWakeLock(PowerManager.SCREEN_BRIGHT_WAKE_LOCK or PowerManager.ACQUIRE_CAUSES_WAKEUP, "beacon:viewer")
        .apply { setReferenceCounted(false) }
    private var heldAt = 0L

    val dark get() = !power.isInteractive

    fun used(now: Long) {
        if (!dark && hold.isHeld && now - heldAt < RENEW_MS) return
        heldAt = now
        // Taken anew: only taking it turns a dark screen on.
        runCatching {
            if (hold.isHeld) hold.release()
            hold.acquire(HOLD_MS)
        }
    }

    fun release() {
        runCatching { if (hold.isHeld) hold.release() }
    }

    private companion object {
        const val HOLD_MS = 120_000L
        const val RENEW_MS = 20_000L
    }
}
