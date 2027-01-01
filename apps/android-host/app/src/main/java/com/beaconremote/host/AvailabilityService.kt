package com.beaconremote.host

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.IBinder
import android.os.Handler
import android.os.Looper
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import kotlin.concurrent.thread
import org.json.JSONObject

/** What the screen shows about this phone. Read by the main screen once a second. */
object HostState {
    @Volatile var status: String = "Not available"
    @Volatile var sharing: Boolean = false
    /** The session running now has its own capture, allowed for it by hand. Android ends that one when another starts. */
    @Volatile var ownCapture: Boolean = false
    @Volatile var paused: Boolean = false
    /** The viewer is connected right now. A session goes on for a while without, and then nobody sees the screen. */
    @Volatile var watched: Boolean = false
    @Volatile var controlling: Boolean = false
    /** A viewer is talking through the phone's speaker right now. */
    @Volatile var talking: Boolean = false
    /** Set by the sharing service so a change here shows in its notification. */
    @Volatile var refreshNotification: (() -> Unit)? = null
}

/**
 * Keeps this phone reachable: signed presence to the server, held open until someone asks for the screen.
 * A request is never acted on here. It opens a visible consent screen, and nothing is captured until the
 * person taps Allow and Android's own screen-capture prompt is accepted.
 */
class AvailabilityService : Service() {
    @Volatile private var running = false
    private var worker: Thread? = null
    private val main = Handler(Looper.getMainLooper())
    @Volatile private var generation = 0L
    private val retry = PresenceRetry()
    /** When to tell the server the push address, by the phone's running clock (ADR 0091): now, or a while after a failure. */
    @Volatile private var addressDue = 0L
    private var networkWatch: android.net.ConnectivityManager.NetworkCallback? = null

    /**
     * A change of network (Wi-Fi to mobile data, back in range): the held presence call is stuck on the old one, so end
     * it and ask again at once instead of waiting out a timeout and the backoff. The first report, the network the phone
     * is already on, changes nothing.
     */
    private fun watchNetwork() {
        if (networkWatch != null) return
        val manager = getSystemService(android.net.ConnectivityManager::class.java) ?: return
        val callback =
            object : android.net.ConnectivityManager.NetworkCallback() {
                private var current: android.net.Network? = null

                override fun onAvailable(network: android.net.Network) {
                    val previous = current
                    current = network
                    if (previous != null && previous != network) changed()
                }

                override fun onLost(network: android.net.Network) {
                    if (network == current) current = null
                    changed()
                }

                private fun changed() {
                    retry.networkChanged()
                    Api.cancelPresence()
                }
            }
        if (runCatching { manager.registerDefaultNetworkCallback(callback) }.isSuccess) networkWatch = callback
    }

    private fun unwatchNetwork() {
        val callback = networkWatch ?: return
        networkWatch = null
        runCatching { getSystemService(android.net.ConnectivityManager::class.java)?.unregisterNetworkCallback(callback) }
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP_COPIES) {
            Copies.stopAll()
            if (!running) stopSelf()
            return if (running) START_STICKY else START_NOT_STICKY
        }
        if (intent?.action == ACTION_STOP) {
            android.util.Log.w("BeaconHost", "Availability stop requested")
            Identity(this).wantsAvailable = false
            if (HostState.sharing) runCatching { startService(Intent(this, CaptureService::class.java).setAction(CaptureService.ACTION_STOP)) }
            // Nobody can connect any more, so Android's screen capture must not stay on either.
            StandingScreen.stop()
            running = false
            generation++
            worker?.interrupt()
            unwatchNetwork()
            Copies.leave()
            HostState.status = "Not available"
            thread(name = "push-forget") { Identity(this).let { Push.forget(applicationContext, it, it.accessBinding()) } }
            stopForeground(STOP_FOREGROUND_REMOVE)
            stopSelf()
            return START_NOT_STICKY
        }
        val identity = Identity(this)
        if (!identity.paired) {
            stopSelf()
            return START_NOT_STICKY
        }
        identity.wantsAvailable = true
        channels(this)
        answered(this, WAITING)
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        val stop = PendingIntent.getService(this, 1, Intent(this, AvailabilityService::class.java).setAction(ACTION_STOP), PendingIntent.FLAG_IMMUTABLE)
        val notification: Notification =
            NotificationCompat.Builder(this, AVAILABLE)
                .setSmallIcon(R.drawable.ic_stat_beacon)
                .setContentTitle("Beacon Remote is available")
                .setContentText(if (identity.unattended) (if (StandingScreen.active) "Your account can connect without asking, even when locked." else "Tap for smooth video. Your account can connect without asking.") else "You approve each request.")
                .setContentIntent(open)
                // Not "Stop": nothing is being shared here. This takes the phone offline.
                .addAction(0, "Go offline", stop)
                .setOngoing(true)
                .build()
        ServiceCompat.startForeground(this, 1, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        if (running) {
            if (intent?.action == ACTION_POKE) {
                addressDue = 0L
                // A healthy call hears of a request by itself; one that died while the phone slept is asked again now.
                if (Api.presenceStuck()) {
                    retry.networkChanged()
                    Api.cancelPresence()
                } else retry.wakeNow()
            }
            return START_STICKY
        }
        running = true
        alive = true
        watchNetwork()
        val run = ++generation
        val binding = identity.accessBinding()
        Copies.watch(this, identity, binding)
        worker = thread(name = "presence") { loop(identity, run, binding) }
        return START_STICKY
    }

    private fun loop(identity: Identity, run: Long, binding: AccessBinding) {
        fun active() = running && generation == run && identity.wantsAvailable && identity.accessBinding() == binding
        // All effects run on the service lifecycle thread. Stop/restart and a
        // queued old response therefore have a defined order, without holding
        // a lifecycle lock across network I/O.
        fun apply(action: () -> Unit) {
            main.post {
                if (!active()) return@post
                try { action() } catch (_: Exception) {
                    running = false
                    generation++
                    identity.wantsAvailable = false
                    HostState.status = "Availability stopped. Open Beacon Remote to retry."
                    runCatching { startService(Intent(this, CaptureService::class.java).setAction(CaptureService.ACTION_STOP)) }
                    StandingScreen.stop()
                    stopForeground(STOP_FOREGROUND_REMOVE)
                    stopSelf()
                }
            }
        }
        val delivery = ConsentRequestDelivery()
        while (active()) {
            try {
                apply { HostState.status = if (HostState.sharing) "Sharing your screen" else "Available" }
                val accessRevision = AccessIntents.fence.revision()
                val before = identity.unattended
                val lan = runCatching { WakeNeighbour.currentLan(this) }.getOrNull()
                val reply = Api.heartbeat(identity, wait = true, handled = delivery.handled, expected = binding, lan = lan)
                if (!active()) return
                // Wake-on-LAN for one of the owner's sleeping computers on this network (ADR 0042), each delivered once.
                reply.optJSONArray("wake")?.let { wake ->
                    for (index in 0 until minOf(wake.length(), 4)) {
                        wake.optJSONObject(index)?.optString("mac")?.let { WakeNeighbour.send(it) }
                    }
                }
                val access = reply.optJSONObject("access")
                if (!before && access?.optString("mode") == "trusted") {
                    // A local disable wins even if its earlier request failed.
                    Api.setAccess(identity, false, expected = binding, onlyIfLocallyDisabled = true)
                }
                retry.succeeded()
                val sessions = reply.optJSONArray("sessions")
                val offered = if (sessions != null && sessions.length() > 0) sessions.getJSONObject(0) else null
                // The server keeps offering it until this phone takes it.
                val early = offered?.optString("approval") == "policy" && before && UnattendedAccess.starting(this)
                val grant = if (early) null else offered
                val grantId = grant?.optString("id")
                // A request with a malformed id or token is dropped; the phone stays available.
                val usable = grant != null && ServerReply.usableGrant(grantId, grant.optString("token"))
                apply {
                    val trusted = access?.optString("mode") == "trusted" && access.optBoolean("allowControl")
                    if (before && AccessIntents.fence.revision() == accessRevision && identity.unattended && access != null && !trusted) {
                        identity.unattended = false
                        startService(Intent(this, CaptureService::class.java).setAction(CaptureService.ACTION_STOP))
                    }
                    if (grant != null && !usable) {
                        android.util.Log.w("BeaconHost", "A malformed request from the server was dropped")
                        // Acknowledged where the id allows it, so it is not offered again, but never answered.
                        if (ServerReply.usableId(grantId)) delivery.claim(grantId, HostState.sharing)
                    }
                    if (grant != null && usable && delivery.claim(grantId, HostState.sharing)) {
                        val policy = grant.optString("approval") == "policy"
                        val helper = grant.optBoolean("viaRelationship")
                        val known = identity.knowsBrowser(grant.optString("viewerKey"))
                        if (UnattendedAccess.accepts(identity.unattended, policy, helper, UnattendedAccess.ready(this), known)) {
                            startForegroundService(Intent(this, CaptureService::class.java)
                                .withAccessBinding(binding)
                                .putExtra("grant", grant.toString()).putExtra("unattended", true))
                        } else if (policy && !UnattendedAccess.asksOnce(identity.unattended, policy, helper, known)) {
                            ShareSession(applicationContext, Grant.from(grant), binding.server, null) {}.decline()
                        } else {
                            askForConsent(grant, binding)
                        }
                    }
                }
                if (addressDue <= android.os.SystemClock.elapsedRealtime()) {
                    addressDue = Long.MAX_VALUE
                    // On its own: a slow or missing Google service must never hold up presence.
                    thread(name = "push-address") {
                        if (runCatching { if (active()) Push.register(applicationContext, identity, binding) }.isFailure) {
                            addressDue = android.os.SystemClock.elapsedRealtime() + ADDRESS_RETRY_MILLIS
                        }
                    }
                }
                if (reply.optBoolean("alerts")) {
                    thread(name = "alerts") { runCatching { if (active()) Alerts.show(applicationContext, identity, binding) } }
                }
                val pause = ServerReply.pollPause(reply.optLong("pollAfterMillis", 0), early, dropped = grant != null && !usable)
                if (pause > 0) Thread.sleep(pause)
            } catch (rejected: Api.Rejected) {
                apply {
                    HostState.status = "Removed from your account"
                    StandingScreen.stop()
                    identity.wantsAvailable = false
                    identity.removed = true
                    running = false
                    generation++
                    stopForeground(STOP_FOREGROUND_REMOVE)
                    stopSelf()
                }
                return
            } catch (error: InterruptedException) {
                return
            } catch (error: Exception) {
                if (!active()) return
                apply { HostState.status = "Offline, retrying" }
                // Interrupted (the service stopping): end quietly, as the sleep it replaces did.
                if (runCatching { retry.pause(retry.afterFailure()) }.isFailure) return
            }
        }
    }

    private fun askForConsent(grant: JSONObject, binding: AccessBinding) {
        val consent = ConsentActivity.requestIntent(this, grant, binding)
        val pending = PendingIntent.getActivity(this, 2, consent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        ask(
            this,
            2,
            NotificationCompat.Builder(this, REQUEST)
                .setSmallIcon(R.drawable.ic_stat_beacon)
                .setContentTitle("Request to see your screen")
                .setContentText("${grant.optString("controller", "Someone")} is asking. Tap to review.")
                .setPriority(NotificationCompat.PRIORITY_MAX)
                .setCategory(NotificationCompat.CATEGORY_CALL)
                .setContentIntent(pending)
                .setFullScreenIntent(pending, true)
                .setAutoCancel(true),
            120_000,
        )
        // With the app already in front, show the request at once as well.
        runCatching { startActivity(consent) }
    }

    override fun onDestroy() {
        running = false
        alive = false
        generation++
        worker?.interrupt()
        unwatchNetwork()
        Copies.leave()
        main.removeCallbacksAndMessages(null)
        super.onDestroy()
    }

    companion object {
        const val ACTION_STOP = "com.beaconremote.host.STOP_AVAILABILITY"
        const val ACTION_STOP_COPIES = "com.beaconremote.host.STOP_COPIES"
        const val AVAILABLE = "available"
        const val REQUEST = "request"
        /** The "tap to check" notice; 1 is availability and 2 a request. */
        const val WAITING = 7
        private const val ADDRESS_RETRY_MILLIS = 10 * 60_000L

        /** Whether the service runs in this process. */
        @Volatile var alive = false
            private set
        private const val ACTION_POKE = "com.beaconremote.host.POKE_AVAILABILITY"

        /** A push arrived: make sure presence runs and its call is alive. Throws when Android does not allow a start now. */
        fun poke(context: Context) {
            context.startForegroundService(Intent(context, AvailabilityService::class.java).setAction(ACTION_POKE))
        }

        private const val QUESTIONS = "questions"
        private const val QUESTIONS_SUMMARY = 6

        /**
         * Shows a question the person must answer. Questions are a complete group, summary included: otherwise Android
         * bundles them with any other notification of this app that is still in the shade, and mutes them.
         */
        fun ask(context: Context, id: Int, question: NotificationCompat.Builder, forMs: Long) {
            val manager = context.getSystemService(NotificationManager::class.java)
            manager.notify(
                QUESTIONS_SUMMARY,
                NotificationCompat.Builder(context, REQUEST)
                    .setSmallIcon(R.drawable.ic_stat_beacon)
                    .setGroup(QUESTIONS).setGroupSummary(true)
                    .setGroupAlertBehavior(NotificationCompat.GROUP_ALERT_CHILDREN)
                    .setAutoCancel(true)
                    .setTimeoutAfter(forMs).build(),
            )
            manager.notify(id, question.setGroup(QUESTIONS).setTimeoutAfter(forMs).build())
        }

        /** Takes a question away; the summary goes with the last one. */
        fun answered(context: Context, id: Int) {
            val manager = context.getSystemService(NotificationManager::class.java)
            manager.cancel(id)
            val left = manager.activeNotifications.any { it.id != id && it.id != QUESTIONS_SUMMARY && it.notification.group == QUESTIONS }
            if (!left) manager.cancel(QUESTIONS_SUMMARY)
        }

        fun channels(context: Context) {
            val manager = context.getSystemService(NotificationManager::class.java)
            manager.createNotificationChannel(NotificationChannel(AVAILABLE, "Availability", NotificationManager.IMPORTANCE_LOW))
            manager.createNotificationChannel(NotificationChannel(REQUEST, "Requests to see your screen", NotificationManager.IMPORTANCE_HIGH))
            SharingNotifications.register(context)
        }

        fun start(context: Context) {
            context.startForegroundService(Intent(context, AvailabilityService::class.java))
        }
    }
}
