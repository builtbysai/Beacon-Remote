package com.beaconremote.host

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

/** Makes a crash on purpose, in debug builds only. Its message must not reach a report. */
class CrashTest : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.hasExtra("reports")) return CrashReports.set(context, intent.getBooleanExtra("reports", false))
        val error = IllegalStateException("private words", java.io.IOException("/sdcard/private-file.txt"))
        if (intent.getBooleanExtra("survive", false)) CrashReports.note(context, error) else throw error
    }
}
