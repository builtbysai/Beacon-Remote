package com.beaconremote.host

import android.app.Activity
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Bundle
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import kotlin.concurrent.thread

/** Takes the page's link and hands it on; the browser stays in front. */
class TunnelActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val link = intent?.dataString
        if (savedInstanceState == null && link != null && TunnelLink.parse(link) != null) {
            ContextCompat.startForegroundService(this, Intent(this, TunnelService::class.java).putExtra(TunnelService.LINK, link))
        }
        // Any website can make such a link; it shows no more than the page of a port the person has open.
        val page = link?.let(TunnelPage::parse)
        if (savedInstanceState == null && page != null && page.port in TunnelService.open) {
            startActivity(Intent(this, TunnelPageActivity::class.java).putExtra(TunnelPageActivity.PORT, page.port).putExtra(TunnelPageActivity.SECURE, page.secure))
        }
        finish()
    }
}

/** Keeps the ports open that a page of Beacon Remote asked for (ADR 0082), visibly, while the person looks at another page. */
class TunnelService : Service() {
    /** Each with its port once it is open. Only touched on the main thread. */
    private val tunnels = LinkedHashMap<PortTunnel, Int?>()
    private val main = Handler(Looper.getMainLooper())

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        show()
        val link = intent?.getStringExtra(LINK)?.let(TunnelLink::parse)
        if (intent?.action == CLOSE) {
            tunnels.keys.toList().forEach(PortTunnel::close)
            tunnels.clear()
            tell()
        } else if (link != null && tunnels.size < MOST) {
            open(link)
        }
        if (tunnels.isEmpty()) end()
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        tunnels.keys.toList().forEach(PortTunnel::close)
        tunnels.clear()
        tell()
        super.onDestroy()
    }

    private fun open(link: TunnelLink) {
        val identity = Identity(this)
        // The site this app was built for, and the one it is paired with.
        val sites = setOfNotNull(PairingText.DEFAULT_SERVER, identity.server.takeIf { identity.paired })
        val tunnel = PortTunnel(link, sites)
        tunnels[tunnel] = null
        thread(name = "tunnel") {
            tunnel.run { port ->
                main.post {
                    if (tunnels.containsKey(tunnel)) {
                        tunnels[tunnel] = port
                        tell()
                        show()
                    }
                }
            }
            main.post {
                if (tunnels.containsKey(tunnel)) {
                    tunnels.remove(tunnel)
                    tell()
                    if (tunnels.isEmpty()) end() else show()
                }
            }
        }
    }

    private fun tell() {
        open = tunnels.values.filterNotNull().toSet()
        watchers.toList().forEach { it() }
    }

    private fun end() {
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    private fun show() {
        getSystemService(NotificationManager::class.java)
            .createNotificationChannel(NotificationChannel(CHANNEL, "Tunnels", NotificationManager.IMPORTANCE_LOW))
        val close = PendingIntent.getService(this, 0, Intent(this, TunnelService::class.java).setAction(CLOSE), PendingIntent.FLAG_IMMUTABLE)
        val ports = tunnels.values.filterNotNull()
        val notification: Notification = NotificationCompat.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_stat_beacon)
            .setContentTitle(if (ports.isEmpty()) "Opening a tunnel" else "Tunnel open")
            .setContentText(if (ports.isEmpty()) "Waiting for the page." else ports.joinToString(prefix = "On this ${HostUi.thing(this)}: ") { "127.0.0.1:$it" })
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .addAction(0, "Close", close)
            .build()
        ServiceCompat.startForeground(this, NOTIFICATION, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
    }

    companion object {
        const val LINK = "link"

        /** The open ports, and who wants to know when they change. Only touched on the main thread. */
        var open: Set<Int> = emptySet()
            private set
        val watchers = mutableSetOf<() -> Unit>()
        private const val CLOSE = "com.beaconremote.host.CLOSE_TUNNELS"
        private const val CHANNEL = "tunnels"
        private const val NOTIFICATION = 82
        private const val MOST = 8
    }
}
