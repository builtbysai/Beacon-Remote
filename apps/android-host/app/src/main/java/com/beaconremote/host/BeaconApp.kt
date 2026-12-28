package com.beaconremote.host

import android.app.Activity
import android.app.Application
import android.os.Bundle

/** Knows when one of this app's own screens is in front: only the person holding the phone may use those (ADR 0095). */
class BeaconApp : Application(), Application.ActivityLifecycleCallbacks {
    override fun onCreate() {
        super.onCreate()
        CrashReports.start(this)
        registerActivityLifecycleCallbacks(this)
    }

    override fun onActivityResumed(activity: Activity) {
        front = activity
    }

    override fun onActivityPaused(activity: Activity) {
        if (front === activity) front = null
    }

    override fun onActivityCreated(activity: Activity, state: Bundle?) {}
    override fun onActivityStarted(activity: Activity) {}
    override fun onActivityStopped(activity: Activity) {}
    override fun onActivitySaveInstanceState(activity: Activity, state: Bundle) {}
    override fun onActivityDestroyed(activity: Activity) {}

    companion object {
        @Volatile private var front: Activity? = null
        val ownScreenInFront get() = front != null
    }
}
