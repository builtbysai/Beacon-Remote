package com.beaconremote.host

import android.app.ActivityManager
import android.app.ApplicationExitInfo
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.os.Build
import androidx.core.app.NotificationCompat
import com.google.android.gms.tasks.Tasks
import com.google.firebase.FirebaseApp
import com.google.firebase.FirebaseOptions
import com.google.firebase.messaging.FirebaseMessaging
import com.google.firebase.messaging.FirebaseMessagingService
import com.google.firebase.messaging.RemoteMessage
import java.util.concurrent.TimeUnit

/**
 * Lets the server wake this app when Android has put it to sleep (ADR 0091). A message carries nothing and allows
 * nothing: the app only asks the server, signed with its own key, what is current. Without the Firebase values (a build
 * without the owner's file) or without Google Play services the phone works as before.
 */
object Push {
    /** Google learns this phone's address only here: once it is paired and its person made it available. */
    private fun messaging(context: Context): FirebaseMessaging? {
        if (BuildConfig.FIREBASE_APP_ID.isEmpty()) return null
        if (FirebaseApp.getApps(context).isEmpty()) {
            val options =
                FirebaseOptions.Builder()
                    .setApplicationId(BuildConfig.FIREBASE_APP_ID)
                    .setApiKey(BuildConfig.FIREBASE_API_KEY)
                    .setProjectId(BuildConfig.FIREBASE_PROJECT)
                    .setGcmSenderId(BuildConfig.FIREBASE_SENDER)
                    .build()
            FirebaseApp.initializeApp(context.applicationContext, options)
        }
        return FirebaseMessaging.getInstance()
    }

    /** Tells the server where to reach this phone, when that changed. Off the main thread; a failure is tried again later. */
    fun register(context: Context, identity: Identity, binding: AccessBinding) {
        val messaging = messaging(context) ?: return
        val token = Tasks.await(messaging.token, 20, TimeUnit.SECONDS)
        val known = "${binding.machineId} $token"
        if (identity.pushAddress == known) return
        Api.setPushAddress(identity, token, binding)
        identity.pushAddress = known
    }

    /** "Go offline": the server forgets the address, and Google the phone. */
    fun forget(context: Context, identity: Identity, binding: AccessBinding) {
        if (identity.pushAddress.isEmpty()) return
        identity.pushAddress = ""
        runCatching { Api.setPushAddress(identity, null, binding) }
        runCatching { messaging(context)?.let { Tasks.await(it.deleteToken(), 20, TimeUnit.SECONDS) } }
    }
}

class PushService : FirebaseMessagingService() {
    override fun onMessageReceived(message: RemoteMessage) {
        val identity = Identity(this)
        if (!identity.paired || !identity.wantsAvailable) return
        // An alert needs no service: it is fetched and shown here. If that fails, the next presence brings it.
        if (message.data["k"] == "alerts") {
            runCatching { Alerts.show(this, identity, identity.accessBinding()) }
            return
        }
        // Stopped by its person in Android's own list of active apps: only they start it again.
        if (!AvailabilityService.alive && stoppedByPerson()) return
        // Android allows a service to start from an urgent message. When it lowered this one's urgency, the person is
        // asked to open the app instead; what waits is shown only after the server confirmed it.
        if (runCatching { AvailabilityService.poke(this) }.isFailure) {
            val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
            AvailabilityService.channels(this)
            getSystemService(NotificationManager::class.java).notify(
                AvailabilityService.WAITING,
                NotificationCompat.Builder(this, AvailabilityService.REQUEST)
                    .setSmallIcon(R.drawable.ic_stat_beacon)
                    .setContentTitle("Beacon Remote")
                    .setContentText("Tap to check for a request.")
                    .setPriority(NotificationCompat.PRIORITY_MAX)
                    .setContentIntent(open)
                    .setTimeoutAfter(120_000)
                    .setAutoCancel(true)
                    .build(),
            )
        }
    }

    private fun stoppedByPerson(): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return false
        val last = runCatching { getSystemService(ActivityManager::class.java).getHistoricalProcessExitReasons(null, 0, 1).firstOrNull() }.getOrNull()
        return last?.reason == ApplicationExitInfo.REASON_USER_REQUESTED
    }

    override fun onNewToken(token: String) {
        // The next presence reply registers it. Only a running service: this alone is no reason to start one.
        if (AvailabilityService.alive) runCatching { AvailabilityService.poke(this) }
    }
}
