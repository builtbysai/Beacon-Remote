package com.beaconremote.host

import android.app.KeyguardManager
import android.content.Context
import android.os.Build
import android.os.Process
import android.os.SystemClock

object UnattendedAccess {
    fun ready(context: Context): Boolean = Build.VERSION.SDK_INT >= 30 &&
        ControlService.enabled(context) && ControlService.instance != null &&
        SharingNotifications.ready(context) &&
        context.getSystemService(KeyguardManager::class.java).let {
            ViewerUnlock.reachable(Identity(context).unlockFromViewer, it.isKeyguardLocked, it.isDeviceLocked)
        }

    /**
     * Just after this app started (an update, a crash), Android has not yet connected the control service it lists as
     * turned on. A request that comes in meanwhile waits for it instead of being refused.
     */
    fun starting(context: Context): Boolean =
        waitsForControl(ControlService.enabled(context), ControlService.instance != null, SystemClock.elapsedRealtime() - Process.getStartElapsedRealtime())

    fun waitsForControl(enabled: Boolean, connected: Boolean, runningMillis: Long): Boolean =
        enabled && !connected && runningMillis < CONTROL_START_MILLIS

    private const val CONTROL_START_MILLIS = 100_000L

    // Policy approval of remembered helpers must never inherit the owner's unattended opt-in.
    // And the browser has to be one that was allowed on this phone before (ADR 0112).
    fun accepts(local: Boolean, policy: Boolean, helper: Boolean, ready: Boolean, known: Boolean): Boolean =
        local && policy && !helper && ready && known

    /** The owner's own request that would need no question if this phone knew the browser: ask, once. */
    fun asksOnce(local: Boolean, policy: Boolean, helper: Boolean, known: Boolean): Boolean =
        local && policy && !helper && !known
}
