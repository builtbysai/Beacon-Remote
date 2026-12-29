package com.beaconremote.host

import android.app.DownloadManager
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.core.app.NotificationCompat

/**
 * What the account's owner chose for this phone on the website (ADR 0094): security, devices, people. The server is asked,
 * signed with the phone's own key, when a push or presence says something waits. Each kind has its own Android channel, so
 * its sound and look are the person's choice in Android's settings.
 */
object Alerts {
    private const val SECURITY = "alert-security"
    private const val DEVICES = "alert-devices"
    private const val PEOPLE = "alert-people"
    private const val FILES = "files"
    private const val PROMPTS = "windows-prompts"

    /** Shows everything that waits. Off the main thread; a failure leaves it waiting on the server. */
    @Synchronized
    fun show(context: Context, identity: Identity, binding: AccessBinding) {
        var shown = emptyList<String>()
        // Asking again confirms the ones just shown. A few rounds are plenty; more comes with the next presence.
        repeat(4) {
            val found = Api.alerts(identity, shown, binding)
            prompts(context, binding, found.prompts)
            val waiting = found.alerts
            if (waiting.isEmpty()) return
            channels(context)
            waiting.forEach { notify(context, binding, it) }
            shown = waiting.map { it.id }
        }
    }

    /**
     * Shows exactly the prompts that are open (ADR 0103): one that was answered at the computer, or closed, goes. Without
     * a word from the server each goes by itself, a little after Windows gives up on it.
     */
    private fun prompts(context: Context, binding: AccessBinding, open: List<Api.Prompt>) {
        val manager = context.getSystemService(NotificationManager::class.java)
        val ids = open.map { it.id }.toSet()
        manager.activeNotifications.filter { it.id == PROMPT && it.tag !in ids }.forEach { manager.cancel(it.tag, PROMPT) }
        if (open.isEmpty()) return
        manager.createNotificationChannel(NotificationChannel(PROMPTS, "A computer asks something", NotificationManager.IMPORTANCE_HIGH))
        for (prompt in open) {
            // The website asks for a sign-in first, and connects only while the prompt is open. The answer is given there.
            val page = Intent(Intent.ACTION_VIEW, Uri.parse("${binding.server}/#answer=${prompt.id}"))
            val tap = PendingIntent.getActivity(context, prompt.id.hashCode(), page, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
            val title = when (prompt.kind) {
                "person" -> "Someone wants to connect"
                "program" -> "A program asks something"
                else -> "Windows asks for permission"
            }
            val locked = NotificationCompat.Builder(context, PROMPTS).setSmallIcon(R.drawable.ic_stat_beacon).setContentTitle("Beacon Remote").setContentText(title).build()
            manager.notify(
                prompt.id,
                PROMPT,
                NotificationCompat.Builder(context, PROMPTS)
                    .setSmallIcon(R.drawable.ic_stat_beacon)
                    .setContentTitle(title)
                    .setContentText(listOf(prompt.computer, prompt.program, prompt.publisher).filter { it.isNotEmpty() }.joinToString(" · "))
                    .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
                    .setPublicVersion(locked)
                    .setPriority(NotificationCompat.PRIORITY_HIGH)
                    .setOnlyAlertOnce(true)
                    .setTimeoutAfter(if (prompt.kind == "program") 3_600_000 else 125_000)
                    .setContentIntent(tap)
                    .setAutoCancel(true)
                    .build(),
            )
        }
    }

    private fun notify(context: Context, binding: AccessBinding, alert: Api.Alert) {
        val channel = when (alert.category) {
            "devices" -> DEVICES
            "people" -> PEOPLE
            else -> SECURITY
        }
        // The website asks for a sign-in first; the id alone opens nothing.
        val page = Intent(Intent.ACTION_VIEW, Uri.parse("${binding.server}/#notice=${alert.id}"))
        val open = PendingIntent.getActivity(context, alert.id.hashCode(), page, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        // On a lock screen and while the screen is shared: what happened, not which device or who.
        val locked = NotificationCompat.Builder(context, channel)
            .setSmallIcon(R.drawable.ic_stat_beacon)
            .setContentTitle("Beacon Remote")
            .setContentText(alert.title)
            .build()
        // Shown twice (the answer got lost), it is still one notification.
        context.getSystemService(NotificationManager::class.java).notify(
            alert.id,
            ALERT,
            NotificationCompat.Builder(context, channel)
                .setSmallIcon(R.drawable.ic_stat_beacon)
                .setContentTitle(alert.title)
                .setContentText(alert.text)
                .setWhen(alert.at)
                .setShowWhen(true)
                .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
                .setPublicVersion(locked)
                .setOnlyAlertOnce(true)
                .setContentIntent(open)
                .setAutoCancel(true)
                .build(),
        )
    }

    /** A file arrived (ADR 0094). Said by the phone itself: the server never learns of files. */
    fun received(context: Context, name: String, count: Int) {
        val manager = context.getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(NotificationChannel(FILES, "Received files", NotificationManager.IMPORTANCE_DEFAULT))
        val title = if (count == 1) "File received" else "$count files received"
        val downloads = PendingIntent.getActivity(
            context, FILE, Intent(DownloadManager.ACTION_VIEW_DOWNLOADS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK), PendingIntent.FLAG_IMMUTABLE,
        )
        val short = NotificationCompat.Builder(context, FILES).setSmallIcon(R.drawable.ic_stat_beacon).setContentTitle("Beacon Remote").setContentText(title).build()
        manager.notify(
            FILE,
            NotificationCompat.Builder(context, FILES)
                .setSmallIcon(R.drawable.ic_stat_beacon)
                .setContentTitle(title)
                .setContentText(name)
                .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
                .setPublicVersion(short)
                // Many files make one sound.
                .setOnlyAlertOnce(true)
                .setContentIntent(downloads)
                .setAutoCancel(true)
                .build(),
        )
    }

    private fun channels(context: Context) {
        val manager = context.getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(NotificationChannel(SECURITY, "Account security", NotificationManager.IMPORTANCE_HIGH))
        manager.createNotificationChannel(NotificationChannel(DEVICES, "Devices", NotificationManager.IMPORTANCE_DEFAULT))
        manager.createNotificationChannel(NotificationChannel(PEOPLE, "People connecting", NotificationManager.IMPORTANCE_DEFAULT))
    }

    private const val ALERT = 4
    private const val FILE = 5
    private const val PROMPT = 6
}
