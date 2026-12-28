package com.beaconremote.host

import android.accessibilityservice.AccessibilityService
import android.content.Context
import android.graphics.Bitmap
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.Display
import androidx.annotation.RequiresApi
import java.util.concurrent.Executors
import java.util.concurrent.RejectedExecutionException
import org.webrtc.CapturerObserver
import org.webrtc.JavaI420Buffer
import org.webrtc.SurfaceTextureHelper
import org.webrtc.VideoCapturer
import org.webrtc.VideoFrame

/** Android takes one screenshot per service every 333 ms (1000 ms before Android 12) and refuses any sooner; a little is added for its own clock. */
private const val SCREENSHOT_INTERVAL_MS = 340L
private const val SCREENSHOT_RETRY_MS = 40L

/** A busy phone can leave one request unanswered: it is asked again. Only a phone that stays silent this long is given up. */
private const val SCREENSHOT_ANSWER_MS = 2_500L
private const val SCREENSHOT_SILENCE_MS = 15_000L

internal fun screenSilent(answeredAt: Long, now: Long): Boolean = now - answeredAt >= SCREENSHOT_SILENCE_MS

/** How long to wait before the next screenshot, when the last was asked for at [askedAt]. */
internal fun untilNextScreenshot(askedAt: Long, now: Long): Long = (askedAt + SCREENSHOT_INTERVAL_MS - now).coerceIn(0L, SCREENSHOT_INTERVAL_MS)

/** Opted-in, low-frame-rate administration. No MediaProjection token or lock-screen workaround. */
@RequiresApi(Build.VERSION_CODES.R)
class AccessibilityCapturer(
    private val context: Context,
    private val allowed: () -> Boolean,
    private val failed: (String) -> Unit,
) : VideoCapturer {
    private val handler = Handler(Looper.getMainLooper())
    private val conversion = Executors.newSingleThreadExecutor()
    private val delivery = Any()
    private var observer: CapturerObserver? = null
    @Volatile private var running = false
    @Volatile private var generation = 0
    // When Android last answered a request, or when asking began. Main thread only.
    private var answeredAt = 0L

    override fun initialize(helper: SurfaceTextureHelper?, context: Context?, observer: CapturerObserver) { this.observer = observer }
    override fun isScreencast() = true
    override fun changeCaptureFormat(width: Int, height: Int, framerate: Int) {}
    override fun startCapture(width: Int, height: Int, framerate: Int) {
        running = true
        handler.post {
            synchronized(delivery) {
                if (!running) return@post
                generation++
                observer?.onCapturerStarted(true)
            }
            answeredAt = SystemClock.elapsedRealtime()
            capture(generation)
        }
    }
    override fun stopCapture() {
        // Wait for an in-flight observer call before the caller disposes the WebRTC source.
        synchronized(delivery) {
            if (running) { running = false; observer?.onCapturerStopped() }
        }
        handler.removeCallbacksAndMessages(null)
        handler.post { generation++ }
    }
    override fun dispose() { stopCapture(); conversion.shutdown() }

    private fun locallyAllowed(): Boolean =
        Identity(context).let { it.unattended && it.wantsAvailable } && UnattendedAccess.ready(context)

    private fun capture(epoch: Int) {
        if (!running || epoch != generation) return
        if (!locallyAllowed()) { failed("Unattended permission is off or the phone is locked"); return }
        // Paused, detached, or without a fresh lease: don't even ask Android for pixels.
        if (!allowed()) { answeredAt = SystemClock.elapsedRealtime(); handler.postDelayed({ capture(epoch) }, 500); return }
        val service = ControlService.instance ?: return
        val askedAt = SystemClock.elapsedRealtime()
        var completed = false
        val timeout = Runnable {
            if (!completed && running && epoch == generation) {
                completed = true
                if (screenSilent(answeredAt, SystemClock.elapsedRealtime())) failed("Screen access did not respond") else capture(epoch)
            }
        }
        handler.postDelayed(timeout, SCREENSHOT_ANSWER_MS)
        try {
            service.takeScreenshot(Display.DEFAULT_DISPLAY, context.mainExecutor, object : AccessibilityService.TakeScreenshotCallback {
                override fun onSuccess(result: AccessibilityService.ScreenshotResult) {
                    if (completed || !running || epoch != generation) { result.hardwareBuffer.close(); return }
                    completed = true
                    answeredAt = SystemClock.elapsedRealtime()
                    handler.removeCallbacks(timeout)
                    try {
                        conversion.execute {
                            result.hardwareBuffer.use { buffer ->
                                if (!running || epoch != generation) return@execute
                                if (locallyAllowed() && allowed()) {
                                    runCatching {
                                        val hardware = Bitmap.wrapHardwareBuffer(buffer, result.colorSpace) ?: error("No screen buffer")
                                        val bitmap = try { hardware.copy(Bitmap.Config.ARGB_8888, false) ?: error("No readable screen") } finally { hardware.recycle() }
                                        try { emit(bitmap) } finally { bitmap.recycle() }
                                    }.onFailure {
                                        // Only the kind of failure is logged, never screen content.
                                        android.util.Log.w("BeaconHost", "Screenshot conversion failed: ${it.javaClass.simpleName}: ${it.message?.take(80)}")
                                        CrashReports.note(context, it)
                                        failed("Screen access failed"); return@execute
                                    }
                                }
                            }
                            if (running && epoch == generation) {
                                handler.postDelayed({ capture(epoch) }, untilNextScreenshot(askedAt, SystemClock.elapsedRealtime()))
                            }
                        }
                    } catch (_: RejectedExecutionException) {
                        result.hardwareBuffer.close()
                    }
                }
                override fun onFailure(errorCode: Int) {
                    if (completed) return
                    completed = true; answeredAt = SystemClock.elapsedRealtime(); handler.removeCallbacks(timeout)
                    if (!running || epoch != generation) return
                    if (errorCode == AccessibilityService.ERROR_TAKE_SCREENSHOT_INTERVAL_TIME_SHORT) {
                        handler.postDelayed({ capture(epoch) }, SCREENSHOT_RETRY_MS)
                    } else { failed("This screen cannot be shared (protected content or permission unavailable)") }
                }
            })
        } catch (_: Exception) { completed = true; handler.removeCallbacks(timeout); failed("Screen access is unavailable") }
    }

    // Reused between pictures so a full-size frame does not allocate a new buffer each time.
    private var staging: java.nio.ByteBuffer? = null

    /**
     * Turns one screenshot into a video frame. libyuv does the colour conversion (the earlier per-pixel loop took longer
     * than the interval between pictures), and the picture keeps the phone's own resolution up to 1920 on its long side.
     */
    private fun emit(original: Bitmap) {
        val width = original.width / 2 * 2
        val height = original.height / 2 * 2
        if (width < 2 || height < 2) return
        val needed = original.rowBytes * original.height
        val bytes = staging?.takeIf { it.capacity() >= needed } ?: java.nio.ByteBuffer.allocateDirect(needed).also { staging = it }
        bytes.clear()
        original.copyPixelsToBuffer(bytes)
        val full = JavaI420Buffer.allocate(width, height)
        try {
            // The bitmap's memory order is R, G, B, A, which libyuv calls ABGR.
            org.webrtc.YuvHelper.ABGRToI420(
                bytes, original.rowBytes,
                full.dataY, full.strideY, full.dataU, full.strideU, full.dataV, full.strideV,
                width, height,
            )
            val scale = minOf(1.0, 1920.0 / maxOf(width, height))
            val out: org.webrtc.VideoFrame.I420Buffer
            if (scale < 1.0) {
                val sw = maxOf(2, (width * scale).toInt() / 2 * 2)
                val sh = maxOf(2, (height * scale).toInt() / 2 * 2)
                out = full.cropAndScale(0, 0, width, height, sw, sh) as org.webrtc.VideoFrame.I420Buffer
            } else {
                out = full
            }
            try {
                synchronized(delivery) {
                    if (running && locallyAllowed() && allowed()) {
                        val frame = VideoFrame(out, 0, System.nanoTime())
                        observer?.onFrameCaptured(frame)
                    }
                }
            } finally {
                if (out !== full) out.release()
            }
        } finally { full.release() }
    }
}
