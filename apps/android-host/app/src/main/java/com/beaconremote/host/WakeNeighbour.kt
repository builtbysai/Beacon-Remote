package com.beaconremote.host

import android.content.Context
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.Inet4Address
import java.net.InetAddress
import java.security.MessageDigest

/**
 * The phone as a Wake-on-LAN neighbour (ADR 0042): it tells the server the name of the local network it is on (the
 * same name a Windows computer on that network computes, so neither learns the other's addresses) and, when the server
 * asks, broadcasts a magic packet for one of the owner's sleeping computers. A phone has no network card that can be
 * woken, so it reports no hardware addresses.
 */
object WakeNeighbour {
    /** The 16-hex-digit name for a network: the first 8 bytes of SHA-256 over "gateway|network/prefix". */
    fun lanName(gateway: String, network: String, prefix: Int): String =
        MessageDigest.getInstance("SHA-256")
            .digest("$gateway|$network/$prefix".toByteArray())
            .take(8)
            .joinToString("") { "%02x".format(it) }

    /** Six 0xFF bytes then the hardware address sixteen times; null for anything but "AA:BB:CC:DD:EE:FF". */
    fun magicPacket(mac: String): ByteArray? {
        if (!Regex("^[0-9A-F]{2}(:[0-9A-F]{2}){5}$").matches(mac)) return null
        val address = mac.split(':').map { it.toInt(16).toByte() }
        return ByteArray(6) { 0xFF.toByte() } + List(16) { address }.flatten().toByteArray()
    }

    /** The network part of an IPv4 address for a prefix length, as dotted text. */
    fun networkOf(address: ByteArray, prefix: Int): String {
        val value = address.fold(0L) { total, byte -> (total shl 8) or (byte.toLong() and 0xFF) }
        val mask = if (prefix <= 0) 0L else (0xFFFFFFFFL shl (32 - prefix.coerceAtMost(32))) and 0xFFFFFFFFL
        val network = value and mask
        return (3 downTo 0).joinToString(".") { ((network shr (it * 8)) and 0xFF).toString() }
    }

    /** The name of the Wi-Fi or Ethernet network the phone is on now, or null (mobile data, no IPv4, no gateway). */
    fun currentLan(context: Context): String? {
        val connectivity = context.getSystemService(ConnectivityManager::class.java) ?: return null
        val network = connectivity.activeNetwork ?: return null
        val capabilities = connectivity.getNetworkCapabilities(network) ?: return null
        if (!capabilities.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) &&
            !capabilities.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)
        ) return null
        val link = connectivity.getLinkProperties(network) ?: return null
        val own = link.linkAddresses.firstOrNull { it.address is Inet4Address } ?: return null
        val gateway = link.routes.firstOrNull { it.isDefaultRoute && it.gateway is Inet4Address }?.gateway ?: return null
        return lanName(gateway.hostAddress ?: return null, networkOf(own.address.address, own.prefixLength), own.prefixLength)
    }

    /** Broadcasts a magic packet on the local network (ports 9 and 7, as Windows computers do). */
    fun send(mac: String): Boolean {
        val packet = magicPacket(mac) ?: return false
        return runCatching {
            DatagramSocket().use { socket ->
                socket.broadcast = true
                val everyone = InetAddress.getByName("255.255.255.255")
                listOf(9, 7).count { port ->
                    runCatching { socket.send(DatagramPacket(packet, packet.size, everyone, port)) }.isSuccess
                } > 0
            }
        }.getOrDefault(false)
    }
}
