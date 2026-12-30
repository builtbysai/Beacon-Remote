package com.beaconremote.host

import android.content.Context
import android.os.SystemClock
import android.util.Log
import java.nio.ByteBuffer
import java.util.concurrent.CompletableFuture
import java.util.concurrent.ConcurrentLinkedQueue
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.RejectedExecutionException
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicLong
import org.json.JSONArray
import org.json.JSONObject
import org.webrtc.DataChannel
import org.webrtc.IceCandidate
import org.webrtc.MediaConstraints
import org.webrtc.PeerConnection
import org.webrtc.PeerConnectionFactory
import org.webrtc.SdpObserver
import org.webrtc.SessionDescription

/** As the server hands them out. */
fun iceServers(list: JSONArray): List<PeerConnection.IceServer> =
    (0 until list.length()).map { index ->
        val entry = list.getJSONObject(index)
        // The server sends one URL as a string and several as an array.
        val urls = entry.optJSONArray("urls")?.let { several -> (0 until several.length()).map { several.getString(it) } }
            ?: listOf(entry.getString("urls"))
        PeerConnection.IceServer.builder(urls)
            .also {
                if (entry.has("username")) it.setUsername(entry.getString("username"))
                if (entry.has("credential")) it.setPassword(entry.getString("credential"))
            }
            .createIceServer()
    }

/**
 * One connection from another of the owner's devices, for one copy (ADR 0119). It is used by one thread; what the
 * connection reports waits for that thread, and what arrives is written on a thread of its own.
 */
class CopyAttempt(
    private val context: Context,
    private val link: String,
    private val otherKey: String,
    sign: (ByteArray) -> ByteArray,
    private val servers: JSONArray,
    receiving: (say: (CopyReply) -> Unit) -> CopyReceiver,
) {
    /** For the other device, in order. */
    val says = ConcurrentLinkedQueue<String>()

    @Volatile var copying = false
        private set
    @Volatile var relayed = false
        private set

    private val proofs = PeerProof.Session(link, sign, System.currentTimeMillis() + 12 * 3_600_000L)
    private val nonce = PeerProof.url(PeerProof.newNonce())
    private var theirs: String? = null
    private val ends = LinkedBlockingQueue<CopyEnd>()
    private val io = Executors.newSingleThreadExecutor()
    private val receiver = receiving(::tell)
    private val waitingBytes = AtomicLong()
    private val gone = CountDownLatch(1)

    @Volatile private var answered = false
    private val candidates = ArrayList<IceCandidate>()
    private var factory: PeerConnectionFactory? = null
    private var peer: PeerConnection? = null
    @Volatile private var channel: DataChannel? = null
    private val began = SystemClock.elapsedRealtime()
    @Volatile private var lastHeard = began
    private var looked = began

    init {
        says += JSONObject().put("t", "hello").put("nonce", nonce).toString()
    }

    /** How it ended, if it did within this time. */
    fun ended(waitMs: Long): CopyEnd? {
        ends.poll(waitMs, TimeUnit.MILLISECONDS)?.let { return it }
        val now = SystemClock.elapsedRealtime()
        if (!copying) return if (now - began > MEETING_MS) CopyEnd.Again.also { Log.i(TAG, "Copy: did not meet, ${where()}") } else null
        if (now - lastHeard > SILENT_MS && waitingBytes.get() == 0L) return CopyEnd.Again.also { Log.i(TAG, "Copy: line silent") }
        if (now - looked > 5_000) {
            looked = now
            peer?.getStats { report ->
                val pair = report.statsMap.values.filter { it.type == "candidate-pair" }
                    .maxByOrNull { (it.members["bytesReceived"] as? Number)?.toLong() ?: 0L }
                relayed = listOf("localCandidateId", "remoteCandidateId").any {
                    report.statsMap[pair?.members?.get(it) as? String]?.members?.get("candidateType") == "relay"
                }
            }
        }
        return null
    }

    private fun where() = "greeted ${theirs != null}, answered $answered, connection ${peer?.connectionState()}, line ${channel?.state()}"

    /** What the other device said, through the server. Null while all is well. */
    fun hear(messages: List<String>): CopyEnd? {
        for (text in messages) {
            val end = runCatching { greeting(JSONObject(text)) }.getOrElse {
                Log.w(TAG, "Copy: greeting failed", it)
                CopyEnd.Again
            }
            if (end != null) return end
        }
        return null
    }

    private fun greeting(said: JSONObject): CopyEnd? {
        when (said.optString("t")) {
            "hello" -> if (theirs == null) theirs = said.getString("nonce") else return CopyEnd.Again
            "offer" -> {
                val over = theirs
                if (over == null || peer != null) return CopyEnd.Again
                val sdp = said.getString("sdp")
                when (PeerProof.device(otherKey, link, "link-from", nonce, sdp, proof(said.getJSONObject("proof")), System.currentTimeMillis())) {
                    PeerProof.Other.PROVEN -> answer(sdp, over)
                    PeerProof.Other.KNOWN -> return CopyEnd.Again
                    PeerProof.Other.STRANGER -> return CopyEnd.Ended("stranger")
                }
            }
            "ice" -> {
                val connection = peer ?: return CopyEnd.Again
                val one = said.getJSONObject("candidate")
                val mid = if (one.isNull("sdpMid")) "" else one.getString("sdpMid")
                connection.addIceCandidate(IceCandidate(mid, one.optInt("sdpMLineIndex", 0), one.getString("candidate")))
            }
            else -> return CopyEnd.Again
        }
        return null
    }

    private fun proof(said: JSONObject): PeerProof.Proof {
        val delegation = said.getJSONObject("delegation")
        val statement = said.getJSONObject("statement")
        return PeerProof.Proof(
            link, delegation.getString("sessionKey"), delegation.getLong("expiresAtMs"), delegation.getString("signature"),
            nonce, statement.getLong("expiresAtMs"), statement.getString("signature"),
        )
    }

    private fun answer(offer: String, over: String) {
        PeerConnectionFactory.initialize(
            PeerConnectionFactory.InitializationOptions.builder(context).setFieldTrials(WebRtcTrials.FIELD_TRIALS).createInitializationOptions(),
        )
        val made = PeerConnectionFactory.builder().createPeerConnectionFactory().also { factory = it }
        val configuration = PeerConnection.RTCConfiguration(iceServers(servers)).apply { sdpSemantics = PeerConnection.SdpSemantics.UNIFIED_PLAN }
        val connection = checkNotNull(made.createPeerConnection(configuration, observer))
        peer = connection
        finish { connection.setRemoteDescription(it, SessionDescription(SessionDescription.Type.OFFER, offer)) }
        val description = checkNotNull(finish { connection.createAnswer(it, MediaConstraints()) })
        finish { connection.setLocalDescription(it, description) }
        val proof = checkNotNull(proofs.proof(0, description.description, over, System.currentTimeMillis(), "link-to"))
        says += JSONObject().put("t", "answer").put("sdp", description.description).put(
            "proof",
            JSONObject()
                .put("delegation", JSONObject().put("sessionId", proof.sessionId).put("sessionKey", proof.sessionKey)
                    .put("expiresAtMs", proof.delegationExpiresAtMs).put("signature", proof.delegationSignature))
                .put("statement", JSONObject().put("nonce", proof.nonce).put("expiresAtMs", proof.statementExpiresAtMs)
                    .put("signature", proof.statementSignature)),
        ).toString()
        // Before the answer the other side can do nothing with them.
        synchronized(candidates) {
            answered = true
            candidates.forEach(::offerWay)
            candidates.clear()
        }
    }

    private fun offerWay(candidate: IceCandidate) {
        says += JSONObject().put("t", "ice").put(
            "candidate",
            JSONObject().put("candidate", candidate.sdp).put("sdpMid", candidate.sdpMid).put("sdpMLineIndex", candidate.sdpMLineIndex),
        ).toString()
    }

    /** One step of the connection's own, done when it says so. */
    private fun finish(step: (SdpObserver) -> Unit): SessionDescription? {
        val result = CompletableFuture<SessionDescription?>()
        step(object : SdpObserver {
            override fun onCreateSuccess(description: SessionDescription) { result.complete(description) }
            override fun onSetSuccess() { result.complete(null) }
            override fun onCreateFailure(reason: String?) { result.completeExceptionally(IllegalStateException(reason)) }
            override fun onSetFailure(reason: String?) { result.completeExceptionally(IllegalStateException(reason)) }
        })
        return result.get(10, TimeUnit.SECONDS)
    }

    private val observer = object : PeerConnection.Observer {
        override fun onIceCandidate(candidate: IceCandidate) = synchronized(candidates) {
            if (answered) offerWay(candidate) else candidates += candidate
        }

        override fun onConnectionChange(state: PeerConnection.PeerConnectionState) {
            if (state == PeerConnection.PeerConnectionState.FAILED || state == PeerConnection.PeerConnectionState.CLOSED) lost()
        }

        override fun onDataChannel(made: DataChannel) {
            if (made.label() != CHANNEL || channel != null) return
            channel = made
            lastHeard = SystemClock.elapsedRealtime()
            made.registerObserver(line)
        }

        override fun onSignalingChange(state: PeerConnection.SignalingState) {}
        override fun onIceConnectionChange(state: PeerConnection.IceConnectionState) {}
        override fun onIceConnectionReceivingChange(receiving: Boolean) {}
        override fun onIceGatheringChange(state: PeerConnection.IceGatheringState) {}
        override fun onIceCandidatesRemoved(removed: Array<out IceCandidate>) {}
        override fun onAddStream(stream: org.webrtc.MediaStream) {}
        override fun onRemoveStream(stream: org.webrtc.MediaStream) {}
        override fun onRenegotiationNeeded() {}
        override fun onAddTrack(receiver: org.webrtc.RtpReceiver, streams: Array<out org.webrtc.MediaStream>) {}
    }

    private val line = object : DataChannel.Observer {
        override fun onBufferedAmountChange(previous: Long) {}

        override fun onStateChange() {
            val state = channel?.state()
            if (state == DataChannel.State.CLOSING || state == DataChannel.State.CLOSED) lost()
        }

        override fun onMessage(buffer: DataChannel.Buffer) {
            // The buffer is only valid during this call.
            val bytes = ByteArray(buffer.data.remaining()).also { buffer.data.get(it) }
            val binary = buffer.binary
            lastHeard = SystemClock.elapsedRealtime()
            copying = true
            // Storage slower than the line: the next attempt carries on from what is written.
            if (waitingBytes.addAndGet(bytes.size.toLong()) > MOST_WAITING) {
                ends += CopyEnd.Again
                return
            }
            work {
                waitingBytes.addAndGet(-bytes.size.toLong())
                val end = if (binary) receiver.bytes(bytes) else receiver.heard(word(String(bytes)))
                if (end != null) ends += end
            }
        }
    }

    /** After what arrived before it: the other side hangs up when it has the last word. */
    private fun lost() {
        gone.countDown()
        work { ends += CopyEnd.Again }
    }

    private fun work(step: () -> Unit) {
        try {
            io.execute {
                runCatching(step).onFailure {
                    Log.w(TAG, "Copy: step failed", it)
                    ends += CopyEnd.Again
                }
            }
        } catch (_: RejectedExecutionException) {
        }
    }

    private fun tell(reply: CopyReply) {
        val text = when (reply) {
            is CopyReply.Have -> JSONObject().put("t", "have").put("items", reply.items)
            is CopyReply.From -> JSONObject().put("t", "from").put("offset", reply.offset).put("sha256", reply.sha256)
            is CopyReply.Done -> JSONObject().put("t", "done").put("name", reply.name)
            is CopyReply.No -> JSONObject().put("t", "no").put("reason", reply.reason)
        }.toString()
        channel?.send(DataChannel.Buffer(ByteBuffer.wrap(text.toByteArray()), false))
    }

    /** The end of this attempt. A last word gets time to arrive. Afterwards nothing here touches the files any more. */
    fun close(end: CopyEnd, stopped: Boolean = false) {
        if (stopped && copying) tell(CopyReply.No("stopped"))
        if (copying && end != CopyEnd.Again) gone.await(if (stopped) 300 else LAST_WORD_MS, TimeUnit.MILLISECONDS)
        io.shutdownNow()
        while (!io.awaitTermination(1, TimeUnit.SECONDS)) Unit
        receiver.rest()
        runCatching { channel?.unregisterObserver() }
        runCatching { channel?.dispose() }
        runCatching { peer?.dispose() }
        runCatching { factory?.dispose() }
    }

    companion object {
        private const val TAG = "BeaconHost"
        private const val CHANNEL = "beacon-copy-v1"
        private const val MEETING_MS = 45_000L
        private const val SILENT_MS = 30_000L
        private const val LAST_WORD_MS = 3_000L
        private const val MOST_WAITING = 64L * 1024 * 1024

        internal fun word(text: String): CopyWord = runCatching {
            val said = JSONObject(text)
            fun number(name: String) = if (said.isNull(name)) null else said.getLong(name)
            when (said.getString("t")) {
                "file" -> CopyWord.File(said.getString("name"), said.getLong("size"), number("modified"))
                "folder" -> CopyWord.Folder(said.getString("name"), said.getLong("items"), said.getLong("size"))
                "item" -> {
                    val at = said.getJSONArray("at")
                    CopyWord.Item((0 until at.length()).map { at.getString(it) }, number("size"), number("modified"))
                }
                "whole" -> CopyWord.Whole
                "fresh" -> CopyWord.Fresh
                "end" -> CopyWord.End(said.getString("sha256"))
                "no" -> CopyWord.No(said.getString("reason"))
                else -> CopyWord.Unknown
            }
        }.getOrDefault(CopyWord.Unknown)
    }
}
