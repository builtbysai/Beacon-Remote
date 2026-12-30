package com.beaconremote.host

import java.security.MessageDigest
import java.util.UUID

/** What the server passed on, and who is there. */
class DeviceMet(val visit: String?, val messages: List<String>, val iceServers: org.json.JSONArray)

/**
 * Where this phone is in its conversation with another device, which the server passes on (ADR 0119). The same rules as
 * `copies.rs`: two that were cut off find each other again instead of answering what an earlier attempt left behind.
 */
class DeviceTalk(through: DeviceTalk? = null) {
    val visit: String = UUID.randomUUID().toString()
    val said = ArrayList<String>()
    var delivered = 0
    var of: String? = through?.of
    var heard: Int = if (through?.of == null) 0 else through.heard

    /** Whether the other side is there with something new. */
    fun meets(visit: String?, messages: Int): Boolean {
        if (visit != null && visit != of) return true
        if (visit == null) {
            // Nobody there: the server holds the next question until somebody is.
            of = null
            heard = 0
        }
        heard += messages
        return false
    }

    /** The other side began again. Nothing was heard from it before: this side's words still hold for it. */
    fun adopts(visit: String?): Boolean {
        if (heard != 0 || visit == null) return false
        of = visit
        return true
    }

    companion object {
        fun text(machine: String, timestamp: Long, nonce: String, link: String, other: String, talk: DeviceTalk, say: List<String>): String {
            val digest = MessageDigest.getInstance("SHA-256").digest(say.joinToString("\n").toByteArray()).joinToString("") { "%02x".format(it) }
            return "beacon-remote:device-link:v1\n$machine\n$timestamp\n$nonce\n$link\n$other\n${talk.visit}\n${talk.delivered}\n$digest\n${talk.of ?: "none"}\n${talk.heard}"
        }

        fun endText(machine: String, timestamp: Long, nonce: String, link: String, other: String, done: Boolean) =
            "beacon-remote:device-link-end:v1\n$machine\n$timestamp\n$nonce\n$link\n$other\n${if (done) "done" else "stopped"}"
    }
}
