package com.beaconremote.host

import android.content.Context
import android.content.Intent
import android.app.KeyguardManager
import android.hardware.display.DisplayManager
import android.os.Handler
import android.os.Looper
import android.util.DisplayMetrics
import android.view.Display
import android.media.projection.MediaProjection
import android.os.SystemClock
import android.util.Log
import java.util.ArrayDeque
import java.util.UUID
import java.util.concurrent.Executors
import java.util.concurrent.RejectedExecutionException
import java.util.concurrent.ScheduledFuture
import java.util.concurrent.TimeUnit
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import org.json.JSONObject
import org.webrtc.DataChannel
import org.webrtc.DefaultVideoDecoderFactory
import org.webrtc.DefaultVideoEncoderFactory
import org.webrtc.EglBase
import org.webrtc.IceCandidate
import org.webrtc.MediaConstraints
import org.webrtc.MediaStreamTrack
import org.webrtc.PeerConnection
import org.webrtc.PeerConnectionFactory
import org.webrtc.RtpTransceiver
import org.webrtc.ScreenCapturerAndroid
import org.webrtc.SdpObserver
import org.webrtc.SessionDescription
import org.webrtc.SurfaceTextureHelper
import org.webrtc.VideoSource
import org.webrtc.VideoTrack

/**
 * One approved screen-sharing session: the signaling socket with its short authorization lease, the screen
 * capture, and the peer connection that carries the picture to the helper's browser.
 *
 * The lease works like the Windows helper's: this side sends a numbered challenge every second and the server
 * echoes it; sharing stops unless a reply to a challenge sent within the last three seconds arrives, so a
 * stalled or revoked session ends by itself. Everything runs on one thread, so no locking is needed.
 */
class ShareSession(
    private val context: Context,
    private val grant: Grant,
    private val server: String,
    private val projectionData: Intent?,
    /** The person chose to let the helper touch and type (and the accessibility service is on). */
    private val controlAllowed: Boolean = false,
    /** The person also allowed the helper to send files to this phone. */
    private val filesAllowed: Boolean = false,
    private val unattended: Boolean = false,
    private val onControl: (Boolean) -> Unit = {},
    private val onPermissionPrompt: ((LivePermissionPrompt?) -> Unit)? = null,
    private val onEnded: (String) -> Unit,
) {
    private val worker = Executors.newSingleThreadScheduledExecutor()
    private var socket: WebSocket? = null
    @Volatile private var ended = false
    private val viewer = ViewerConnection()
    private val permissions = LivePermissionRequest()
    private var permissionsVersion = 0
    private var advertised = emptySet<LivePermission>()
    private var dataTransportAvailable = false
    @Volatile private var paused = false

    // A started file outlives a lost connection, not the session.
    private val keptFile = KeptPart<FileReceiver.Incoming> { it.delete(context) }
    // Files received and waiting to be written, counted for the whole session rather than one connection.
    private val fileBudget = FileBudget()

    // Lease bookkeeping, in SystemClock.elapsedRealtime milliseconds.
    private val started = SystemClock.elapsedRealtime()
    private var sequence = 0L
    private val challenges = ArrayDeque<Pair<String, Long>>()
    @Volatile private var lastLease = 0L
    // The lease clock starts here: at the session start, and again after a re-attach.
    @Volatile private var leaseEpoch = started
    // Unattended sessions survive a short loss of this phone's connection (ADR 0086).
    // While reconnecting, nothing is captured or injected and the lease must be earned again.
    @Volatile private var reconnectDeadline = 0L
    private var lastReconnectAttempt = 0L
    private var connectedOnce = false
    @Volatile private var iceOverride: org.json.JSONArray? = null
    private var ticker: ScheduledFuture<*>? = null

    private var egl: EglBase? = null
    private var factory: PeerConnectionFactory? = null
    private var source: VideoSource? = null
    private var track: VideoTrack? = null
    // Attended only, and only when the phone's owner turned sound sharing on: the phone's playback sound.
    private var sound: SoundCapture? = null
    private var soundSource: org.webrtc.AudioSource? = null
    private var soundTrack: org.webrtc.AudioTrack? = null
    private var capturer: org.webrtc.VideoCapturer? = null
    private var helper: SurfaceTextureHelper? = null
    private var peer: PeerConnection? = null
    private var control: RemoteControl? = null
    private var files: FileReceiver? = null
    private var uiTree: UiTreeChannel? = null
    private var copyOrders: CopyOrders? = null
    private var screenWidth = 0
    private var screenHeight = 0
    private var displayListener: DisplayManager.DisplayListener? = null

    /** The screen's real size now, in pixels: it changes when the phone is turned. */
    private fun currentSize(): Pair<Int, Int> {
        val manager = context.getSystemService(DisplayManager::class.java)
        val metrics = DisplayMetrics()
        @Suppress("DEPRECATION")
        manager.getDisplay(Display.DEFAULT_DISPLAY).getRealMetrics(metrics)
        return metrics.widthPixels to metrics.heightPixels
    }

    /** What is sent to the helper: at most 1920 on the long side (sharp text), even numbers (the encoder needs them). */
    private fun captureSize(width: Int, height: Int): Pair<Int, Int> {
        val scale = minOf(1.0, 1920.0 / maxOf(width, height))
        return ((width * scale).toInt() / 2 * 2) to ((height * scale).toInt() / 2 * 2)
    }

    /** The phone was turned (or its resolution changed): resize the capture and the control mapping, and tell the viewer. */
    private fun screenChanged() {
        if (ended) return
        val (width, height) = currentSize()
        if (width == screenWidth && height == screenHeight) return
        screenWidth = width
        screenHeight = height
        val (captureWidth, captureHeight) = captureSize(width, height)
        runCatching { capturer?.changeCaptureFormat(captureWidth, captureHeight, 60) }
        control?.resize(width, height)
    }

    /** Callbacks from OkHttp and WebRTC can arrive after the session has shut its thread down; they are dropped. */
    private fun post(block: () -> Unit) {
        try {
            worker.execute(block)
        } catch (_: RejectedExecutionException) {
        }
    }

    /** Refuses the request without sharing anything. */
    fun decline() {
        post {
            connect(accepted = false)
        }
    }

    fun start() {
        post { connect(accepted = true) }
    }

    fun stop() {
        // Diagnostic: the stack shows which path asked the session to stop.
        Log.w("BeaconHost", "Sharing stop requested", Throwable("stop caller"))
        post {
            end("Sharing stopped", tell = true)
        }
    }

    /** Offers a file the person picked on this phone. [onResult] receives a reason when nothing was offered. */
    fun sendFile(uri: android.net.Uri, onResult: (String) -> Unit) = post {
        val receiver = files
        if (receiver == null) onResult("File sending is not available in this session.") else receiver.sendFile(uri, onResult)
    }

    /** Whether the notification should offer Send file now. Advisory: the transfer checks again when it starts. */
    fun canSendFile(): Boolean = files?.canSend() == true

    fun setPaused(value: Boolean) {
        post {
            paused = value
            if (value) {
                control?.release()
                control?.dropQueued()
            }
            refreshVideo()
            refreshPermissionOptions()
            socket?.send(JSONObject().put("type", "paused").put("paused", value).toString())
        }
    }

    fun decidePermission(sessionId: String, id: String, generation: Long, allow: Boolean) {
        post {
            if (sessionId != grant.id) return@post
            val request = permissions.find(id, generation) ?: return@post
            val approved = allow && request.scope in availablePermissions(generation)
            val prompt = permissions.respond(id, generation, approved, SystemClock.elapsedRealtime()) ?: return@post
            onPermissionPrompt?.invoke(null)
            sendPermissionDecision(prompt, approved)
            refreshPermissionOptions()
        }
    }

    private fun availablePermissions(generation: Long): Set<LivePermission> {
        if (permissionsVersion != 1 || onPermissionPrompt == null || !canShare(generation) || !localActionsAllowed()) return emptySet()
        if (!holderPastLock()) return emptySet()
        return buildSet {
            if (!filesAllowed && files?.isOpen() == true && !permissions.allowed(generation, LivePermission.FILES)) add(LivePermission.FILES)
            if (files?.isOpen() == true && !permissions.allowed(generation, LivePermission.RECORDING)) add(LivePermission.RECORDING)
            if (dataTransportAvailable && control == null && ControlService.enabled(context) && ControlService.instance != null &&
                !permissions.allowed(generation, LivePermission.CONTROL)) add(LivePermission.CONTROL)
            // Reading the screen's structure (ADR 0064) is its own approval, offered once the phone's control service is on.
            if (uiTree?.isOpen() == true && ControlService.enabled(context) && ControlService.instance != null &&
                !permissions.allowed(generation, LivePermission.UI_TREE)) add(LivePermission.UI_TREE)
        }
    }

    /** Whether a viewer in this session may see and use the lock screen. */
    private fun viewerMayUnlock(): Boolean = ViewerUnlock.allowed(unattended, Identity(context).unlockFromViewer)

    /** What a viewer was already allowed carries on while the phone is unlocked, or locked when it may unlock it. */
    private fun deviceUnlocked(): Boolean =
        context.getSystemService(KeyguardManager::class.java).let {
            ViewerUnlock.reachable(viewerMayUnlock(), it.isKeyguardLocked, it.isDeviceLocked)
        }

    /** The person holding the phone is asked a question only past its lock. */
    private fun holderPastLock(): Boolean =
        context.getSystemService(KeyguardManager::class.java).let { ViewerUnlock.mayAskHolder(it.isKeyguardLocked, it.isDeviceLocked) }

    private fun refreshPermissionOptions() {
        val available = availablePermissions(viewer.generation)
        permissions.cancelIfUnavailable(SystemClock.elapsedRealtime(), available)?.let {
            onPermissionPrompt?.invoke(null)
            sendPermissionDecision(it, false)
        }
        if (!viewer.owns(viewer.generation) || available == advertised) return
        advertised = available
        socket?.send(JSONObject().put("type", "permission-options")
            .put("generation", viewer.generation)
            .put("scopes", org.json.JSONArray(available.map { it.wire })).toString())
    }

    private fun sendPermissionDecision(prompt: LivePermissionPrompt, approved: Boolean) {
        socket?.send(JSONObject().put("type", "permission-decision")
            .put("generation", prompt.generation).put("id", prompt.id).put("approved", approved).toString())
    }

    private fun signaling(): Request =
        Request.Builder().url(server.replaceFirst("http", "ws") + "/api/sessions/${grant.id}/signal?role=machine")
            .header("Authorization", "Bearer ${grant.token}").build()

    private fun connect(accepted: Boolean, resume: Boolean = false) {
        val request = signaling()
        socket =
            Api.http.newWebSocket(
                request,
                object : WebSocketListener() {
                    override fun onOpen(webSocket: WebSocket, response: Response) {
                        post {
                            if (resume) {
                                // Same bearer, same session. The server drops the old viewer so it reconnects and
                                // asks for a fresh offer; the lease restarts from zero.
                                if (webSocket !== socket || ended) return@post
                                if (!localActionsAllowed()) {
                                    end("Sharing is no longer allowed here")
                                    return@post
                                }
                                leaseEpoch = SystemClock.elapsedRealtime()
                                lastLease = 0L
                                challenges.clear()
                                reconnectDeadline = 0L
                                Log.i(TAG, "Reconnected after a short network loss")
                                return@post
                            }
                            connectedOnce = true
                            if (!accepted || !SharingNotifications.ready(context)) {
                                webSocket.send(JSONObject().put("type", "consent").put("accepted", false).toString())
                                end(if (accepted) "Sharing notifications are unavailable" else "Declined")
                                return@post
                            }
                            val consent = JSONObject().put("type", "consent").put("accepted", true).put("resumable", true).put("reattaches", true)
                            // Control was asked for but not allowed: the viewer is told it is view only.
                            if (grant.capability == "desktop:control" && !controlAllowed) consent.put("control", false)
                            webSocket.send(consent.toString())
                            ticker = worker.scheduleAtFixedRate({ tick() }, 0, 1000, TimeUnit.MILLISECONDS)
                            runCatching { beginMedia() }.onFailure {
                                Log.w(TAG, "Screen capture could not start", it)
                                CrashReports.note(context, it)
                                end("Could not start screen capture")
                            }
                            // Starting the capture can take seconds on a busy phone, and no lease could be asked for meanwhile.
                            // Nothing is sent before the first fresh lease.
                            leaseEpoch = SystemClock.elapsedRealtime()
                        }
                    }

                    override fun onMessage(webSocket: WebSocket, text: String) {
                        post { runCatching { handle(JSONObject(text)) }.onFailure { Log.w(TAG, "Bad signaling message", it); CrashReports.note(context, it) } }
                    }

                    override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                        post { if (webSocket === socket) end("Connection closed") }
                    }

                    override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                        Log.w(TAG, "Signaling failed", t)
                        // The server answering "no" (stopped, revoked, expired) is final; only silence is waited out.
                        val refused = response?.code in listOf(401, 403, 404, 410)
                        post {
                            if (webSocket !== socket) return@post
                            if (refused && reconnectDeadline != 0L) end("The session is over") else connectionLost()
                        }
                    }
                },
            )
    }

    /** The signaling socket failed. The session waits briefly for the network: what was allowed stays allowed until it ends. */
    private fun connectionLost() {
        if (ended) return
        // A retry that failed while already waiting just keeps waiting until the window closes.
        if (reconnectDeadline != 0L) return
        if (connectedOnce) {
            reconnectDeadline = SystemClock.elapsedRealtime() + RECONNECT_WINDOW
            lastReconnectAttempt = SystemClock.elapsedRealtime()
            // Stop sending and release input now; the capture keeps its place but the lease is not fresh.
            viewer.detach()
            control?.release()
            control?.dropQueued()
            closePeer()
            Log.i(TAG, "Connection lost; waiting up to ${RECONNECT_WINDOW / 1000} s for the network")
            return
        }
        end("Connection lost")
    }

    private fun tick() {
        if (ended) return
        val watched = viewer.connected(viewer.generation) && leased()
        if (HostState.watched != watched) {
            HostState.watched = watched
            HostState.refreshNotification?.invoke()
        }
        if (!SharingNotifications.ready(context)) {
            end("Sharing notifications are unavailable")
            return
        }
        val now = SystemClock.elapsedRealtime()
        if (unattended && now - maxOf(started, control?.lastActivity ?: 0L, files?.lastActivity ?: 0L) >= 30 * 60 * 1000L) {
            end("Unattended session ended after 30 minutes without input")
            return
        }
        if (!Identity(context).wantsAvailable || (unattended && (!Identity(context).unattended || !UnattendedAccess.ready(context)))) {
            end("Unattended access was turned off or the phone was locked")
            return
        }
        if (reconnectDeadline != 0L) {
            if (now >= reconnectDeadline) {
                end("Connection lost")
            } else if (now - lastReconnectAttempt >= RECONNECT_RETRY) {
                lastReconnectAttempt = now
                runCatching { socket?.cancel() }
                connect(accepted = true, resume = true)
            }
            return
        }
        // Authorization lapses without a fresh reply: nothing keeps sharing on its own.
        if (now - leaseEpoch >= MAX_AGE && (lastLease == 0L || now - lastLease >= MAX_AGE)) {
            end("Authorization lapsed")
            return
        }
        control?.quietCheck()
        inspectVideoTiming(now)
        refreshPermissionOptions()
        sequence += 1
        challenges.addLast(sequence.toString() to now)
        while (challenges.size > 4) challenges.removeFirst()
        socket?.send(JSONObject().put("type", "renew").put("nonce", sequence.toString()).toString())
    }

    // Enabled explicitly through Android's local log-tag setting for physical diagnostics.
    // Only aggregate media timings are logged, never media, input, SDP or credentials.
    private var lastVideoInspection = 0L
    private var previousVideoTiming: DoubleArray? = null
    private fun inspectVideoTiming(now: Long) {
        if (!Log.isLoggable("BeaconPerformance", Log.DEBUG) || now - lastVideoInspection < 5000) return
        val connection = peer ?: return
        val generation = viewer.generation
        if (!canShare(generation)) return
        lastVideoInspection = now
        connection.getStats { report -> post {
            if (peer !== connection || !canShare(generation)) return@post
            val video = report.statsMap.values.firstOrNull { it.type == "outbound-rtp" && it.members["kind"] == "video" } ?: return@post
            val members = video.members
            fun number(name: String) = (members[name] as? Number)?.toDouble() ?: Double.NaN
            val sample = doubleArrayOf(report.timestampUs / 1000, number("framesEncoded"), number("totalEncodeTime"), number("packetsSent"), number("totalPacketSendDelay"))
            val previous = previousVideoTiming
            previousVideoTiming = sample
            if (previous == null || sample[0] <= previous[0] || sample[1] <= previous[1]) return@post
            val frames = sample[1] - previous[1]
            val fps = frames * 1000 / (sample[0] - previous[0])
            val encodeMs = (sample[2] - previous[2]) * 1000 / frames
            val packets = sample[3] - previous[3]
            val sendMs = if (packets > 0) (sample[4] - previous[4]) * 1000 / packets else Double.NaN
            val room = report.statsMap.values.mapNotNull { it.members["availableOutgoingBitrate"] as? Number }.maxOfOrNull { it.toLong() / 1000 }
            Log.d("BeaconPerformance", "video fps=$fps encodeMs=$encodeMs packetQueueMs=$sendMs roomKbps=$room targetKbps=${number("targetBitrate") / 1000} keyFrames=${number("keyFramesEncoded")} plis=${number("pliCount")} resentKb=${number("retransmittedBytesSent") / 1000}")
        } }
    }

    private fun handle(message: JSONObject) {
        if (ended) return
        when (message.optString("type")) {
            "joined" -> {
                permissionsVersion = message.optInt("permissionsVersion")
                // After a re-attach the server hands out a fresh relay user; the old allocation may still be held.
                message.optJSONArray("iceServers")?.let { iceOverride = it }
            }
            "permission-prompt" -> {
                if (permissionsVersion != 1) return
                val scope = LivePermission.entries.firstOrNull { it.wire == message.optString("scope") } ?: return
                val generation = message.optLong("generation", -1)
                val id = message.optString("id")
                if (runCatching { UUID.fromString(id).toString() }.getOrNull() != id) return
                val prompt = LivePermissionPrompt(grant.id, id, generation, message.optLong("timeoutMs"), scope)
                if (scope !in availablePermissions(generation) || !permissions.begin(prompt, SystemClock.elapsedRealtime())) {
                    sendPermissionDecision(prompt, false)
                    return
                }
                onPermissionPrompt?.invoke(prompt)
            }
            "permission-dismiss" -> {
                if (permissions.cancel(message.optString("id"), message.optLong("generation", -1))) onPermissionPrompt?.invoke(null)
            }
            "permission-commit" -> {
                val generation = message.optLong("generation", -1)
                val id = message.optString("id")
                val prompt = permissions.find(id, generation)
                if (prompt == null) {
                    Log.w("BeaconHost", "Permission commit for an unknown or expired request")
                    return
                }
                val stillAvailable = prompt.scope in availablePermissions(generation)
                Log.i("BeaconHost", "Permission commit for ${prompt.scope.wire}: available=$stillAvailable")
                if (stillAvailable &&
                    permissions.commit(id, generation, SystemClock.elapsedRealtime())) {
                    when (prompt.scope) {
                        LivePermission.FILES, LivePermission.RECORDING -> files?.publishReady()
                        // The channel itself checks the approval on every request, so there is nothing to open.
                        LivePermission.UI_TREE -> Unit
                        LivePermission.CONTROL -> openInput(generation, "beacon-approved-input-v1:$id") {
                            permissions.allowed(generation, LivePermission.CONTROL) && deviceUnlocked()
                        }
                    }
                    refreshPermissionOptions()
                }
            }
            "lease" -> {
                val nonce = message.optString("nonce")
                val entry = challenges.firstOrNull { it.first == nonce } ?: return
                challenges.remove(entry)
                if (SystemClock.elapsedRealtime() - entry.second < MAX_AGE) {
                    val waited = !leased()
                    lastLease = maxOf(lastLease, entry.second)
                    // The channel can open before this; files are taken only from here on.
                    if (waited) files?.publishReady()
                    refreshVideo()
                    refreshPermissionOptions()
                }
            }
            "answer" -> {
                if (!viewer.owns(message.optLong("generation", 0))) return
                val proven = viewerProven(message)
                pageProven = proven
                if (unattended && !proven) return end("That browser is not one you allowed on this phone")
                if (proven && !unattended && controlAllowed && grant.own && grant.approval == "policy") {
                    Identity(context).let { if (it.unattended) it.rememberBrowser(grant.viewerKey) }
                }
                peer?.setRemoteDescription(
                    object : SimpleSdpObserver() {},
                    SessionDescription(SessionDescription.Type.ANSWER, message.getString("sdp")),
                )
            }
            "candidate" -> {
                if (!viewer.owns(message.optLong("generation", 0))) return
                peer?.addIceCandidate(
                    IceCandidate(
                        if (message.isNull("sdpMid")) "" else message.getString("sdpMid"),
                        message.optInt("sdpMLineIndex", 0),
                        message.getString("candidate"),
                    ),
                )
            }
            "viewer-detached" -> {
                // Nothing is sent while nobody is watching; the capture keeps its place for a quick return.
                viewer.detach()
                closePeer()
            }
            "viewer-resumed" -> {
                if (viewer.resume(message.optLong("generation", -1))) openPeer()
            }
            "ended" -> end("Ended")
        }
    }

    private fun beginMedia() {
        PeerConnectionFactory.initialize(
            PeerConnectionFactory.InitializationOptions.builder(context).setEnableInternalTracer(false).setFieldTrials(WebRtcTrials.FIELD_TRIALS).createInitializationOptions(),
        )
        val standingContext = if (unattended && StandingScreen.active) StandingScreen.sharedContext else null
        val eglBase = EglBase.create(standingContext).also { egl = it }
        val canRecord = context.checkSelfPermission(android.Manifest.permission.RECORD_AUDIO) == android.content.pm.PackageManager.PERMISSION_GRANTED
        val shareSound = android.os.Build.VERSION.SDK_INT >= 29 && canRecord && (!unattended || StandingScreen.active)
        // A trusted viewer hears the microphone when the owner allowed it (ADR 0057), in any kind of session.
        val shareMic = Identity(context).shareMic && canRecord
        val builder =
            PeerConnectionFactory.builder()
                .setVideoEncoderFactory(DefaultVideoEncoderFactory(eglBase.eglBaseContext, true, true))
                .setVideoDecoderFactory(DefaultVideoDecoderFactory(eglBase.eglBaseContext))
        if (shareSound) {
            val capture = SoundCapture({ (capturer as? ScreenCapturerAndroid)?.mediaProjection ?: StandingScreen.audioProjection }, mixMicrophone = shareMic).also { sound = it }
            builder.setAudioDeviceModule(
                org.webrtc.audio.JavaAudioDeviceModule.builder(context)
                    .setAudioBufferCallback(capture)
                    .setUseHardwareAcousticEchoCanceler(false)
                    .setUseHardwareNoiseSuppressor(false)
                    .createAudioDeviceModule(),
            )
        }
        val peerFactory = builder.createPeerConnectionFactory().also { factory = it }
        if (shareSound || shareMic) {
            // What the phone plays is not speech: no echo cancelling, noise suppression, gain or high-pass filtering.
            val raw = MediaConstraints().apply {
                for (name in listOf("googEchoCancellation", "googAutoGainControl", "googNoiseSuppression", "googHighpassFilter", "googTypingNoiseDetection"))
                    mandatory.add(MediaConstraints.KeyValuePair(name, "false"))
            }
            soundSource = peerFactory.createAudioSource(raw)
            soundTrack = peerFactory.createAudioTrack("beacon-sound", soundSource).also { it.setEnabled(false) }
        }
        val videoSource = peerFactory.createVideoSource(true).also { source = it }
        track = peerFactory.createVideoTrack("beacon-screen", videoSource).also { it.setEnabled(false) }
        val surfaces = SurfaceTextureHelper.create("screen-capture", eglBase.eglBaseContext).also { helper = it }
        val projection = if (unattended && StandingScreen.active) {
            // Fast sharing is on: smooth video from the always-on capture instead of screenshots.
            PersistentCapturer({ canShare(viewer.generation) }, { reason -> post { end(reason) } })
        } else if (unattended && android.os.Build.VERSION.SDK_INT >= 30) {
            AccessibilityCapturer(context, {
                canShare(viewer.generation)
            }, { reason -> post { end(reason) } })
        } else {
            ScreenCapturerAndroid(
                projectionData ?: error("No capture permission"),
                object : MediaProjection.Callback() {
                    override fun onStop() {
                        post { end("Screen capture was stopped") }
                    }
                },
            )
        }
        capturer = projection
        projection.initialize(surfaces, context, videoSource.capturerObserver)
        val (realWidth, realHeight) = currentSize()
        screenWidth = realWidth
        screenHeight = realHeight
        val (width, height) = captureSize(realWidth, realHeight)
        projection.startCapture(width, height, 60)
        val listener =
            object : DisplayManager.DisplayListener {
                override fun onDisplayAdded(displayId: Int) {}

                override fun onDisplayRemoved(displayId: Int) {}

                override fun onDisplayChanged(displayId: Int) {
                    if (displayId == Display.DEFAULT_DISPLAY) post { screenChanged() }
                }
            }
        displayListener = listener
        context.getSystemService(DisplayManager::class.java).registerDisplayListener(listener, Handler(Looper.getMainLooper()))
        openPeer()
    }

    private fun openPeer() {
        closePeer()
        val peerFactory = factory ?: return
        val iceList = iceOverride ?: grant.iceServers
        val servers = iceServers(iceList)
        val configuration =
            PeerConnection.RTCConfiguration(servers).apply {
                sdpSemantics = PeerConnection.SdpSemantics.UNIFIED_PLAN
                // Video and optional control/files share one ICE transport;
                // gathering each separately can exhaust a bounded TURN session.
                bundlePolicy = PeerConnection.BundlePolicy.MAXBUNDLE
                if (grant.relayOnly) iceTransportsType = PeerConnection.IceTransportsType.RELAY
            }
        val thisGeneration = viewer.generation
        val connection =
            peerFactory.createPeerConnection(
                configuration,
                object : PeerConnection.Observer {
                    override fun onIceCandidate(candidate: IceCandidate) {
                        post {
                            if (!viewer.owns(thisGeneration)) return@post
                            socket?.send(
                                JSONObject()
                                    .put("type", "candidate")
                                    .put("candidate", candidate.sdp)
                                    .put("sdpMid", candidate.sdpMid)
                                    .put("sdpMLineIndex", candidate.sdpMLineIndex)
                                    .put("generation", thisGeneration)
                                    .toString(),
                            )
                        }
                    }

                    override fun onSignalingChange(state: PeerConnection.SignalingState) {}
                    override fun onConnectionChange(state: PeerConnection.PeerConnectionState) {
                        post {
                            val connected = state == PeerConnection.PeerConnectionState.CONNECTED
                            if (!viewer.connectionChanged(thisGeneration, connected)) return@post
                            if (!connected) control?.release()
                            if (connected) files?.publishReady()
                            refreshVideo()
                            refreshPermissionOptions()
                        }
                    }
                    override fun onIceConnectionChange(state: PeerConnection.IceConnectionState) {}
                    override fun onIceConnectionReceivingChange(receiving: Boolean) {}
                    override fun onIceGatheringChange(state: PeerConnection.IceGatheringState) {}
                    override fun onIceCandidatesRemoved(candidates: Array<out IceCandidate>) {}
                    override fun onAddStream(stream: org.webrtc.MediaStream) {}
                    override fun onRemoveStream(stream: org.webrtc.MediaStream) {}
                    override fun onDataChannel(channel: org.webrtc.DataChannel) {}
                    override fun onRenegotiationNeeded() {}
                    override fun onAddTrack(receiver: org.webrtc.RtpReceiver, streams: Array<out org.webrtc.MediaStream>) {}
                },
            ) ?: return
        peer = connection
        val screen = track ?: return
        val sender = connection.addTrack(screen, listOf("beacon-screen"))
        // getSenders/getTransceivers create Java wrappers. Compare the native sender's stable ID,
        // not wrapper identity, or direction and codec preferences silently never reach this sender.
        connection.transceivers.firstOrNull { it.sender.id() == sender.id() }?.direction = RtpTransceiver.RtpTransceiverDirection.SEND_ONLY
        soundTrack?.let { audio ->
            val audioSender = connection.addTrack(audio, listOf("beacon-screen"))
            connection.transceivers.firstOrNull { it.sender.id() == audioSender.id() }?.direction = RtpTransceiver.RtpTransceiverDirection.SEND_ONLY
        }
        // Bound screen-change bursts instead of letting old pictures accumulate in the sender pacer.
        // Preserve spatial resolution while allowing congestion control to reduce the video rate.
        runCatching { connection.setBitrate(150_000, 2_000_000, 4_000_000) }
        // Hardware H.264 first where the phone has it; the browser picks what both sides support.
        runCatching {
            val codecs = peerFactory.getRtpSenderCapabilities(MediaStreamTrack.MediaType.MEDIA_TYPE_VIDEO).codecs
            val ordered = codecs.filter { it.name == "H264" } + codecs.filter { it.name != "H264" }
            connection.transceivers.firstOrNull { it.sender.id() == sender.id() }?.setCodecPreferences(ordered)
        }.onFailure { Log.w(TAG, "Video codec preferences could not be applied") }
        Log.i("BeaconHost", "Control decision: capability=${grant.capability} allowed=$controlAllowed service=${ControlService.instance != null}")
        if (grant.capability == "desktop:control" && controlAllowed && ControlService.instance != null) {
            // The input channel is made here, before the offer, as the Windows host does.
            openInput(thisGeneration, "beacon-input-v1") { true }
        }
        // Negotiate SCTP with the first offer so an approved input lane can open later.
        if (filesAllowed || onPermissionPrompt != null) {
            connection.createDataChannel("beacon-files-v1", DataChannel.Init().apply { ordered = true })?.let { channel ->
                dataTransportAvailable = true
                if (FileReceiver.supported) {
                    val permitted = { filesAllowed || permissions.allowed(thisGeneration, LivePermission.FILES) }
                    files = FileReceiver(context, channel, permitted, {
                        permitted() && canShare(thisGeneration) && localActionsAllowed()
                    }, { permissions.allowed(thisGeneration, LivePermission.RECORDING) && canShare(thisGeneration) }, {
                        viewer.connected(thisGeneration) && leased()
                    }, keptFile, fileBudget).also { it.start() }
                }
            }
        }
        // The owner's own page may have files come straight from another of their devices (ADR 0119).
        if (grant.own && FileReceiver.supported) {
            connection.createDataChannel("beacon-copies-v1", DataChannel.Init().apply { ordered = true })?.let { channel ->
                copyOrders?.close()
                copyOrders = CopyOrders(context, channel, { pageProven && viewer.connected(thisGeneration) && leased() }, {
                    (filesAllowed || permissions.allowed(thisGeneration, LivePermission.FILES)) && canShare(thisGeneration) && localActionsAllowed()
                }).also { it.start() }
            }
        }
        // Semantic targets (ADR 0064): a channel that answers only once the person on this phone approves it.
        if (onPermissionPrompt != null && ControlService.enabled(context) && ControlService.instance != null) {
            connection.createDataChannel("beacon-ui-tree-v1", DataChannel.Init().apply { ordered = true })?.let { channel ->
                uiTree?.close()
                uiTree = UiTreeChannel(channel, {
                    permissions.allowed(thisGeneration, LivePermission.UI_TREE) && canShare(thisGeneration) &&
                        localActionsAllowed() && deviceUnlocked()
                }).also { it.start() }
            }
        }
        // A trusted viewer may talk through the speaker when the owner allowed it: an extra receive-only audio line,
        // muted until the viewer asks and the phone agrees (see setTalk).
        if (Identity(context).talkIn && grant.capability == "desktop:control" && controlAllowed && ControlService.instance != null) {
            runCatching {
                val talk = connection.addTransceiver(
                    MediaStreamTrack.MediaType.MEDIA_TYPE_AUDIO,
                    RtpTransceiver.RtpTransceiverInit(RtpTransceiver.RtpTransceiverDirection.RECV_ONLY),
                )
                talkReceiver = talk.receiver
                talk.receiver.track()?.setEnabled(false)
            }
        }
        connection.createOffer(
            object : SimpleSdpObserver() {
                override fun onCreateSuccess(description: SessionDescription) {
                    post {
                        if (!viewer.owns(thisGeneration)) return@post
                        connection.setLocalDescription(
                            object : SimpleSdpObserver() {
                                override fun onSetSuccess() {
                                    post {
                                        runCatching { tuneVideoSender(connection) }
                                        if (viewer.owns(thisGeneration)) {
                                            socket?.send(
                                                JSONObject()
                                                    .put("type", "offer")
                                                    .put("sdp", description.description)
                                                    .put("generation", thisGeneration)
                                                    .also { offer ->
                                                        // Beside the offer, a public proof of who made it (ADR 0061).
                                                        peerProof(description.description, thisGeneration.toLong())
                                                            ?.let { offer.put("peer", it) }
                                                    }
                                                    .toString(),
                                            )
                                        }
                                    }
                                }
                            },
                            description,
                        )
                    }
                }
            },
            MediaConstraints(),
        )
    }

    private var talkReceiver: org.webrtc.RtpReceiver? = null

    // Peer authentication (ADR 0061): a key minted for this session and delegated by this phone's identity key.
    private val peerSession: PeerProof.Session? by lazy {
        runCatching {
            PeerProof.Session(
                grant.id,
                { bytes -> Identity(context).signBytes(bytes) },
                System.currentTimeMillis() + 12L * 3_600_000L,
            )
        }.getOrNull()
    }

    // The nonce of the offer that is out: the browser's answer has to name it (ADR 0112).
    private var offerNonce = ""

    /** The page behind this connection holds the key the server named. */
    @Volatile private var pageProven = false

    private fun viewerProven(message: JSONObject): Boolean {
        val proof = message.optJSONObject("peer") ?: return false
        if (proof.optString("key") != grant.viewerKey) return false
        return PeerProof.viewerProven(
            grant.viewerKey, grant.id, message.optLong("generation", 0), offerNonce, message.getString("sdp"),
            proof.optLong("expiresAtMs"), proof.optString("signature"), System.currentTimeMillis(),
        )
    }

    private fun peerProof(sdp: String, generation: Long): JSONObject? {
        val proof = peerSession?.proof(generation, sdp, PeerProof.newNonce(), System.currentTimeMillis()) ?: return null
        offerNonce = proof.nonce
        return JSONObject()
            .put(
                "delegation",
                JSONObject()
                    .put("sessionId", proof.sessionId)
                    .put("sessionKey", proof.sessionKey)
                    .put("expiresAtMs", proof.delegationExpiresAtMs)
                    .put("signature", proof.delegationSignature),
            )
            .put(
                "statement",
                JSONObject()
                    .put("nonce", proof.nonce)
                    .put("expiresAtMs", proof.statementExpiresAtMs)
                    .put("signature", proof.statementSignature),
            )
    }

    /** Keep text resolution within a bounded video budget; responsiveness also depends on sender queue time. */
    private fun tuneVideoSender(connection: PeerConnection) {
        val sender = connection.senders.firstOrNull { it.track()?.kind() == "video" } ?: return
        val parameters = sender.parameters
        parameters.degradationPreference = org.webrtc.RtpParameters.DegradationPreference.MAINTAIN_RESOLUTION
        for (encoding in parameters.encodings) {
            encoding.maxBitrateBps = 4_000_000
            encoding.minBitrateBps = 150_000
            encoding.maxFramerate = 60
            encoding.scaleResolutionDownBy = 1.0
        }
        sender.parameters = parameters
    }

    private fun openInput(generation: Long, label: String, permitted: () -> Boolean) {
        Log.i("BeaconHost", "Open input requested: label=$label existing=${control != null} peer=${peer != null}")
        if (control != null) {
            Log.w("BeaconHost", "Input channel not opened: control is already active")
            return
        }
        val channel = peer?.createDataChannel(label, DataChannel.Init().apply { ordered = true })
        if (channel == null) {
            Log.w("BeaconHost", "Input channel not opened: no peer connection")
            return
        }
        Log.i("BeaconHost", "Input channel opened for an approved control request")
        control = RemoteControl(channel, grant.id, screenWidth, screenHeight, {
            permitted() && canShare(generation) && localActionsAllowed()
        }, mayTouch = {
            // Let in by hand, they stay out of this app's screens; the owner's own trusted access already has them.
            !permissions.asking && (unattended || !BeaconApp.ownScreenInFront)
        }, offerFile = { uri -> files?.sendFile(uri) { reason -> if (reason.isNotEmpty()) Log.i("BeaconHost", "Copied file not offered: $reason") } }, onTalk = ::setTalk, mayUnlock = { viewerMayUnlock() }) { active -> post { if (viewer.owns(generation)) onControl(active) } }.also { it.start() }
    }

    private fun localActionsAllowed(): Boolean = Identity(context).let { identity ->
        identity.wantsAvailable && if (unattended) {
            identity.unattended && UnattendedAccess.ready(context)
        } else {
            SharingNotifications.ready(context)
        }
    }

    private fun leased(): Boolean = lastLease != 0L && SystemClock.elapsedRealtime() - lastLease < MAX_AGE

    private fun canShare(generation: Long): Boolean = !paused && !ended && viewer.connected(generation) && leased()

    /**
     * A trusted viewer's voice on the phone's speaker (ADR 0058). It is only ever on while the owner's switch is on, the
     * phone is unlocked, and sharing is not paused; the receiving track is muted at every other moment.
     */
    private fun setTalk(on: Boolean): String {
        val track = talkReceiver?.track()
        if (!on) {
            track?.setEnabled(false)
            HostState.talking = false
            HostState.refreshNotification?.invoke()
            return "off"
        }
        if (track == null || !Identity(context).talkIn || paused || ended) return "disabled"
        if (context.getSystemService(android.app.KeyguardManager::class.java).isKeyguardLocked) return "locked"
        track.setEnabled(true)
        HostState.talking = true
        HostState.refreshNotification?.invoke()
        return "on"
    }

    private fun refreshVideo() {
        val live = canShare(viewer.generation) && localActionsAllowed()
        track?.setEnabled(live)
        soundTrack?.setEnabled(live)
        // Pause, Stop or a lost viewer ends any talking at once.
        if (!live && HostState.talking) setTalk(false)
    }

    private fun closePeer() {
        previousVideoTiming = null
        talkReceiver?.track()?.setEnabled(false)
        talkReceiver = null
        HostState.talking = false
        permissions.detach()
        advertised = emptySet()
        dataTransportAvailable = false
        onPermissionPrompt?.invoke(null)
        track?.setEnabled(false)
        soundTrack?.setEnabled(false)
        control?.stop()
        control = null
        onControl(false)
        files?.stop()
        files = null
        uiTree?.close()
        uiTree = null
        copyOrders?.close()
        copyOrders = null
        pageProven = false
        peer?.let {
            runCatching { it.close() }
            runCatching { it.dispose() }
        }
        peer = null
    }

    /** [tell]: a session that began says goodbye; one that was declined already gave its answer. */
    private fun end(reason: String, tell: Boolean = ticker != null) {
        if (ended) return
        Log.i(TAG, "Session ended: $reason")
        ended = true
        viewer.detach()
        displayListener?.let { runCatching { context.getSystemService(DisplayManager::class.java).unregisterDisplayListener(it) } }
        ticker?.cancel(false)
        // A silent goodbye looks like a lost network, and the viewer would wait for a return.
        if (tell) runCatching { socket?.send(JSONObject().put("type", "stop").toString()) }
        runCatching { socket?.close(1000, null) }
        // Without a fresh word from the server the goodbye may not have arrived.
        if (tell && !leased()) Farewell.say(signaling(), if (reconnectDeadline != 0L) reconnectDeadline else SystemClock.elapsedRealtime() + RECONNECT_WINDOW)
        closePeer()
        keptFile.end()
        runCatching { capturer?.stopCapture() }
        runCatching { capturer?.dispose() }
        runCatching { helper?.dispose() }
        runCatching { soundTrack?.dispose() }
        runCatching { soundSource?.dispose() }
        runCatching { track?.dispose() }
        runCatching { source?.dispose() }
        runCatching { sound?.stop() }
        runCatching { factory?.dispose() }
        runCatching { egl?.release() }
        onEnded(reason)
        worker.shutdown()
    }

    private open class SimpleSdpObserver : SdpObserver {
        override fun onCreateSuccess(description: SessionDescription) {}
        override fun onSetSuccess() {}
        override fun onCreateFailure(error: String?) {}
        override fun onSetFailure(error: String?) {}
    }

    private companion object {
        const val MAX_AGE = 3000L
        const val RECONNECT_WINDOW = 120_000L
        const val RECONNECT_RETRY = 2_000L
        const val TAG = "BeaconHost"
    }
}
