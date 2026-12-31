package com.beaconremote.host

import java.util.UUID
import java.util.concurrent.TimeUnit
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import org.json.JSONArray
import org.json.JSONObject

/** A request for this phone's screen, as the server hands it out in a presence reply. */
data class Grant(
    val id: String,
    val token: String,
    val controller: String,
    val capability: String,
    val approval: String?,
    val iceServers: JSONArray,
    val relayOnly: Boolean,
    val reconnectSeconds: Int,
    /** The browser's own public key (ADR 0112), or empty. */
    val viewerKey: String,
    /** Asked for by the account this phone belongs to, not by a person it is shared with. */
    val own: Boolean,
) {
    companion object {
        fun from(json: JSONObject) =
            Grant(
                id = json.getString("id"),
                token = json.getString("token"),
                controller = json.optString("controller", "Someone"),
                capability = json.optString("capability", "desktop:view"),
                approval = json.optString("approval").ifEmpty { null },
                iceServers = json.optJSONArray("iceServers") ?: JSONArray(),
                relayOnly = json.optString("iceTransportPolicy") == "relay",
                reconnectSeconds = json.optInt("reconnectSeconds", 120),
                viewerKey = json.optString("viewerKey"),
                own = !json.optBoolean("viaRelationship"),
            )
    }
}

class PairingFailed(message: String) : Exception(message)

object Api {
    val http: OkHttpClient =
        OkHttpClient.Builder()
            .connectTimeout(10, TimeUnit.SECONDS)
            .readTimeout(30, TimeUnit.SECONDS)
            .callTimeout(40, TimeUnit.SECONDS)
            .build()
    private val json = "application/json".toMediaType()

    /** A reply's text, at most [ServerReply.MAX_BYTES]: a longer one fails like a lost network. */
    private fun replyText(response: Response): String = response.body?.let { ServerReply.text(it.byteStream()) } ?: "{}"

    /** This run of the app. The server learns from a new one that the app was started again (ADR 0086). */
    private val run: String = UUID.randomUUID().toString()

    /** What presence signs: protocol v2, which binds this run of the app. */
    internal fun presenceMessage(machine: String, timestamp: Long, nonce: String, run: String) =
        "beacon-remote:heartbeat:v2\n$machine\n$timestamp\n$nonce\n$run"

    /**
     * An https origin, or the emulator's route to the development computer. A debug build also accepts loopback, which on a
     * phone is only an `adb reverse` tunnel to a test server; a release build never does. Anything else is refused.
     */
    fun validServer(input: String): String? {
        val trimmed = input.trim().trimEnd('/')
        val url = trimmed.toHttpUrlOrNull() ?: return null
        val local = url.host == "10.0.2.2" || (BuildConfig.DEBUG && (url.host == "127.0.0.1" || url.host == "localhost"))
        if (!(url.scheme == "https" || (url.scheme == "http" && local))) return null
        if (url.encodedPath != "" && url.encodedPath != "/") return null
        if (url.query != null || url.fragment != null || url.username.isNotEmpty() || url.password.isNotEmpty()) return null
        return trimmed
    }

    fun enroll(server: String, code: String, name: String, publicKey: String): String {
        val body =
            JSONObject()
                .put("version", 1)
                .put("code", code.trim())
                .put("name", name.trim())
                .put("publicKey", publicKey)
        val request = Request.Builder().url("$server/api/agent/enroll").post(body.toString().toRequestBody(json)).build()
        http.newCall(request).execute().use { response ->
            if (!response.isSuccessful) throw PairingFailed("Code not accepted. Get a new one.")
            return JSONObject(replyText(response)).getString("machineId")
        }
    }

    /** The phone asks to be paired: the server answers with a short code to show and a secret to collect the result. */
    class DevicePairing(val userCode: String, val pollToken: String, val expiresInSeconds: Int)

    fun startDevicePairing(server: String, name: String, publicKey: String): DevicePairing {
        val body = JSONObject().put("version", 1).put("name", name.trim()).put("publicKey", publicKey)
        val request = Request.Builder().url("$server/api/device-pairing/start").post(body.toString().toRequestBody(json)).build()
        http.newCall(request).execute().use { response ->
            if (!response.isSuccessful) throw PairingFailed("No code right now. Try again in a minute.")
            val answer = JSONObject(replyText(response))
            return DevicePairing(answer.getString("userCode"), answer.getString("pollToken"), answer.optInt("expiresInSeconds", 600))
        }
    }

    /** Returns the machine id once a signed-in person approved the code, null while it is still waiting. */
    fun pollDevicePairing(server: String, pollToken: String): String? {
        val body = JSONObject().put("pollToken", pollToken)
        val request = Request.Builder().url("$server/api/device-pairing/poll").post(body.toString().toRequestBody(json)).build()
        http.newCall(request).execute().use { response ->
            if (!response.isSuccessful) return null
            val answer = JSONObject(replyText(response))
            return when (answer.optString("status")) {
                "approved" -> answer.getString("machineId")
                "expired" -> throw PairingFailed("That code expired. Ask for a new one.")
                else -> null
            }
        }
    }

    /** Signed presence. With wait the server holds the call until someone asks for this phone. */
    fun heartbeat(
        identity: Identity,
        wait: Boolean,
        handled: String?,
        expected: AccessBinding = identity.accessBinding(),
        lan: String? = null,
    ): JSONObject {
        if (!identity.paired || identity.accessBinding() != expected) throw java.io.IOException("Pairing changed")
        val timestamp = System.currentTimeMillis()
        val nonce = UUID.randomUUID().toString()
        val signature = identity.sign(presenceMessage(expected.machineId, timestamp, nonce, run))
        val body =
            JSONObject()
                .put("version", 1)
                .put("machineId", expected.machineId)
                .put("timestamp", timestamp)
                .put("nonce", nonce)
                .put("instanceId", run)
                .put("phone", true)
                .put("signature", signature)
        // The local network's name, so the phone can wake the owner's computers on it (ADR 0042). No addresses of its
        // own: a phone cannot be woken this way.
        if (lan != null && Regex("^[0-9a-f]{16}$").matches(lan)) {
            body.put("network", JSONObject().put("macs", org.json.JSONArray()).put("lan", lan))
        }
        val query = buildString {
            if (wait) append("?wait=1")
            if (handled != null) append(if (isEmpty()) "?" else "&").append("handled=").append(handled)
        }
        if (identity.accessBinding() != expected) throw java.io.IOException("Pairing changed")
        val request = Request.Builder().url("${expected.server}/api/agent/heartbeat$query").post(body.toString().toRequestBody(json)).build()
        val call = http.newCall(request)
        presence = call
        presenceSince = android.os.SystemClock.elapsedRealtime()
        try {
            call.execute().use { response ->
                if (response.code == 401 || response.code == 409) throw Rejected()
                if (!response.isSuccessful) throw java.io.IOException("Presence failed (${response.code})")
                return JSONObject(replyText(response))
            }
        } finally {
            if (presence === call) presence = null
        }
    }

    /** The presence call being held open, if any: a change of network ends it (it is stuck on the old network). */
    @Volatile private var presence: okhttp3.Call? = null

    @Volatile private var presenceSince = 0L

    /** The server answers a held call within 15 seconds; one open for longer was cut off while the phone slept. */
    fun presenceStuck(): Boolean = presence != null && android.os.SystemClock.elapsedRealtime() - presenceSince > 17_000

    internal fun pushMessage(machine: String, timestamp: Long, nonce: String, token: String?) =
        "beacon-remote:push:v1\n$machine\n$timestamp\n$nonce\n${token ?: ""}"

    /** Where the server can wake this phone (ADR 0091), or null to be taken off its list. */
    fun setPushAddress(identity: Identity, token: String?, expected: AccessBinding) {
        if (identity.accessBinding() != expected || !identity.paired) throw java.io.IOException("Pairing changed")
        val timestamp = System.currentTimeMillis()
        val nonce = UUID.randomUUID().toString()
        val body = JSONObject().put("version", 1).put("machineId", expected.machineId)
            .put("timestamp", timestamp).put("nonce", nonce).put("token", token ?: JSONObject.NULL)
            .put("signature", identity.sign(pushMessage(expected.machineId, timestamp, nonce, token)))
        val request = Request.Builder().url("${expected.server}/api/agent/push").post(body.toString().toRequestBody(json)).build()
        http.newCall(request).execute().use { response ->
            if (!response.isSuccessful) throw java.io.IOException("The server did not accept the push address")
        }
    }

    /**
     * Prepared while the phone still has its key: says that its person removed it, so it leaves the list on the website
     * too. Run it off the main thread; false when the server could not be told.
     */
    fun leaving(identity: Identity): () -> Boolean {
        val binding = identity.accessBinding()
        val timestamp = System.currentTimeMillis()
        val nonce = UUID.randomUUID().toString()
        val body = JSONObject().put("version", 1).put("machineId", binding.machineId).put("timestamp", timestamp).put("nonce", nonce)
            .put("signature", identity.sign("beacon-remote:uninstall:v1\n${binding.machineId}\n$timestamp\n$nonce"))
        val request = Request.Builder().url("${binding.server}/api/agent/uninstall-done").post(body.toString().toRequestBody(json)).build()
        // 401: the website removed it already.
        return { runCatching { http.newCall(request).execute().use { it.isSuccessful || it.code == 401 } }.getOrDefault(false) }
    }

    /** Something the account's owner wants this phone to show (ADR 0094). */
    class Alert(val id: String, val category: String, val title: String, val text: String, val at: Long)

    /** A question that waits on one of the owner's computers now (ADR 0103): Windows' own, a program's, or a person who wants to connect. */
    class Prompt(val id: String, val kind: String, val computer: String, val program: String, val publisher: String)

    /** What this phone should show: new alerts, and every prompt that is open. */
    class Waiting(val alerts: List<Alert>, val prompts: List<Prompt>)

    internal fun alertsMessage(machine: String, timestamp: Long, nonce: String, shown: List<String>) =
        "beacon-remote:alerts:v1\n$machine\n$timestamp\n$nonce\n${shown.joinToString(",")}"

    /** What waits for this phone, oldest first. `shown` are those it has just shown, which the server does not send again. */
    fun alerts(identity: Identity, shown: List<String>, expected: AccessBinding): Waiting {
        if (identity.accessBinding() != expected || !identity.paired) throw java.io.IOException("Pairing changed")
        val timestamp = System.currentTimeMillis()
        val nonce = UUID.randomUUID().toString()
        val body = JSONObject().put("version", 1).put("machineId", expected.machineId)
            .put("timestamp", timestamp).put("nonce", nonce).put("shown", JSONArray(shown))
            .put("signature", identity.sign(alertsMessage(expected.machineId, timestamp, nonce, shown)))
        val request = Request.Builder().url("${expected.server}/api/agent/alerts").post(body.toString().toRequestBody(json)).build()
        http.newCall(request).execute().use { response ->
            if (!response.isSuccessful) throw java.io.IOException("Alerts failed (${response.code})")
            val answer = JSONObject(replyText(response))
            val open = answer.optJSONArray("prompts") ?: JSONArray()
            val prompts = (0 until minOf(open.length(), 10)).map { index ->
                val one = open.getJSONObject(index)
                Prompt(UUID.fromString(one.getString("id")).toString(), one.optString("kind"), one.getString("name"), one.optString("program"), one.optString("publisher"))
            }
            val list = answer.optJSONArray("alerts") ?: JSONArray()
            val alerts = (0 until minOf(list.length(), 10)).map { index ->
                val one = list.getJSONObject(index)
                Alert(
                    UUID.fromString(one.getString("id")).toString(),
                    one.optString("category"),
                    one.getString("title"),
                    one.optString("text"),
                    runCatching { java.time.Instant.parse(one.getString("at")).toEpochMilli() }.getOrDefault(timestamp),
                )
            }
            return Waiting(alerts, prompts)
        }
    }

    /** Ends the held presence call at once (it fails, and the caller asks again on the new network). */
    fun cancelPresence() {
        presence?.cancel()
    }

    class Rejected : Exception("The server no longer accepts this phone")
    @Synchronized
    fun setAccess(identity: Identity, unattended: Boolean, expected: AccessBinding = identity.accessBinding(), onlyIfLocallyDisabled: Boolean = false) {
        if (identity.accessBinding() != expected || !identity.paired) throw java.io.IOException("Pairing changed")
        if (onlyIfLocallyDisabled && identity.unattended) return
        val timestamp = System.currentTimeMillis()
        val nonce = UUID.randomUUID().toString()
        val mode = if (unattended) "trusted" else "attended"
        val message = "beacon-remote:access:v1\n${expected.machineId}\n$timestamp\n$nonce\n$mode\n$unattended"
        val body = JSONObject().put("version", 1).put("machineId", expected.machineId)
            .put("timestamp", timestamp).put("nonce", nonce).put("mode", mode).put("allowControl", unattended)
            .put("signature", identity.sign(message))
        if (identity.accessBinding() != expected) throw java.io.IOException("Pairing changed")
        val request = Request.Builder().url("${expected.server}/api/agent/access").post(body.toString().toRequestBody(json)).build()
        http.newCall(request).execute().use { response ->
            if (!response.isSuccessful) throw java.io.IOException("The server did not accept the access setting")
        }
    }
}
