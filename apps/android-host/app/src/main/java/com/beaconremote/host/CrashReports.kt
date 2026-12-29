package com.beaconremote.host

import android.content.Context
import com.google.firebase.FirebaseApp
import com.google.firebase.FirebaseOptions
import com.google.firebase.crashlytics.FirebaseCrashlytics

/** The owner's Google project, for push (ADR 0091) and crash reports (ADR 0098). Nothing starts it by itself. */
object Google {
    /** Null in a build without the owner's Firebase values. */
    @Synchronized
    fun ready(context: Context): Boolean {
        if (BuildConfig.FIREBASE_APP_ID.isEmpty()) return false
        if (FirebaseApp.getApps(context).isNotEmpty()) return true
        val options =
            FirebaseOptions.Builder()
                .setApplicationId(BuildConfig.FIREBASE_APP_ID)
                .setApiKey(BuildConfig.FIREBASE_API_KEY)
                .setProjectId(BuildConfig.FIREBASE_PROJECT)
                .setGcmSenderId(BuildConfig.FIREBASE_SENDER)
                .build()
        // Crash reporting comes with it, switched off, and hooks itself in here: so it may never see an error as it is.
        val app = context.applicationContext
        if (!CrashReports.enabled(app)) CrashReports.forget(app)
        CrashReports.guard({ CrashReports.enabled(app) }) { FirebaseApp.initializeApp(app, options) }
        return true
    }
}

/**
 * Crash reports to Google, only when the person switched them on (ADR 0098). A report holds the kind of error and where
 * in the code it happened. The error's own words stay on the phone: they can name a file, an address or a device.
 */
object CrashReports {
    /** What Google's code gets to see instead of an error. [original] is for Android's own handler, on this phone. */
    class Report private constructor(kind: String, cause: Report?, @Transient val original: Throwable) : Exception(kind, cause) {
        companion object {
            /** The same places in the code and the kinds of error, without a word of any message. */
            fun of(error: Throwable, depth: Int = 0): Report {
                val cause = error.cause?.takeIf { it !== error && depth < 8 }?.let { of(it, depth + 1) }
                return Report(error.javaClass.name, cause, error).apply { stackTrace = error.stackTrace }
            }
        }
    }

    private fun settings(context: Context) = context.getSharedPreferences("reports", Context.MODE_PRIVATE)

    fun enabled(context: Context) = settings(context).getBoolean("crashes", false)

    /** At app start. Without the person's yes Google's code is not even loaded here. */
    fun start(context: Context) {
        if (enabled(context) && Google.ready(context)) FirebaseCrashlytics.getInstance().isCrashlyticsCollectionEnabled = true
    }

    fun set(context: Context, on: Boolean) {
        // First, while it still says no: getting ready then throws away what an earlier run left.
        if (!Google.ready(context)) return
        settings(context).edit().putBoolean("crashes", on).commit()
        FirebaseCrashlytics.getInstance().isCrashlyticsCollectionEnabled = on
    }

    /** An error the app survived. */
    fun note(context: Context, error: Throwable) {
        if (enabled(context) && Google.ready(context)) FirebaseCrashlytics.getInstance().recordException(Report.of(error))
    }

    /** Google's files from before. Only while its code is not running yet. */
    fun forget(context: Context) {
        java.io.File(context.filesDir, ".crashlytics.v3").deleteRecursively()
    }

    /**
     * Runs [install], which adds Google's crash handler, and puts one of ours before it and one behind it. While reports
     * are off Google's is passed over: it would keep the crash and send it once they are on.
     */
    fun guard(on: () -> Boolean, install: () -> Unit) {
        val android = Thread.getDefaultUncaughtExceptionHandler()
        Thread.setDefaultUncaughtExceptionHandler { thread, error ->
            android?.uncaughtException(thread, (error as? Report)?.original ?: error)
        }
        install()
        val google = Thread.getDefaultUncaughtExceptionHandler()
        Thread.setDefaultUncaughtExceptionHandler { thread, error ->
            if (on()) google?.uncaughtException(thread, Report.of(error)) else android?.uncaughtException(thread, error)
        }
    }
}
