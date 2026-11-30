package com.beaconremote.host

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

/**
 * After a restart, or after an update of this app (Android stops the app to replace it), becomes available again only
 * if the person had left this phone available.
 */
class BootReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (!restartsAvailability(intent.action)) return
        val identity = Identity(context)
        if (identity.paired && identity.wantsAvailable) AvailabilityService.start(context)
    }
}

/** The broadcasts after which availability resumes: a restart, or this app replaced by an update. */
fun restartsAvailability(action: String?): Boolean =
    action == Intent.ACTION_BOOT_COMPLETED || action == Intent.ACTION_MY_PACKAGE_REPLACED
