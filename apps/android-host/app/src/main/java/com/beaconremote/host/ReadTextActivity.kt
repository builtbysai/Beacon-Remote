package com.beaconremote.host

import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Rect
import android.graphics.RectF
import android.net.Uri
import android.os.Bundle
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.Toast
import androidx.core.content.IntentCompat
import com.google.mlkit.common.MlKitException
import com.google.mlkit.vision.common.InputImage
import com.google.mlkit.vision.text.TextRecognition
import com.google.mlkit.vision.text.latin.TextRecognizerOptions
import kotlin.concurrent.thread
import kotlin.math.max
import kotlin.math.min

/**
 * Copies text out of a picture, such as a screenshot of a remote screen (ADR 0092). The person picks or shares the
 * picture, marks the part to read, sees the text and copies it. The picture stays in this screen's memory: it is not
 * sent, saved or read by itself, and nothing reaches the clipboard without "Copy".
 */
class ReadTextActivity : Activity() {
    private var picture: Bitmap? = null
    private var closed = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val shared = if (intent.action == Intent.ACTION_SEND) IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java) else null
        when {
            shared != null -> open(shared)
            savedInstanceState == null -> pick()
            else -> message("Choose a picture.")
        }
    }

    override fun onDestroy() {
        closed = true
        super.onDestroy()
    }

    @Suppress("DEPRECATION")
    private fun pick() = startActivityForResult(Intent(Intent.ACTION_GET_CONTENT).addCategory(Intent.CATEGORY_OPENABLE).setType("image/*"), REQUEST_PICK)

    @Deprecated("Uses the platform result API the host app already targets")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        val uri = data?.data
        if (requestCode != REQUEST_PICK) return
        if (resultCode == RESULT_OK && uri != null) open(uri) else if (picture == null) finish()
    }

    private fun open(uri: Uri) {
        // Another app must not make this one read its own private files through a file address.
        if (uri.scheme != "content" || uri.authority.orEmpty().startsWith(packageName)) return message("This picture could not be opened.")
        message("Opening…")
        thread(name = "read-text-open") {
            val opened = runCatching { decode(uri) }.getOrNull()
            runOnUiThread { if (!closed) if (opened == null) message("This picture could not be opened.") else choose(opened) }
        }
    }

    private fun decode(uri: Uri): Bitmap? {
        val size = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        contentResolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, size) }
        if (size.outWidth <= 0 || size.outHeight <= 0) return null
        val options = BitmapFactory.Options().apply { inSampleSize = sampleSize(size.outWidth, size.outHeight) }
        return contentResolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, options) }
    }

    private fun message(value: String) {
        val root = HostUi.column(this)
        root.addView(HostUi.headline(this, "Copy text", 28f))
        root.addView(HostUi.text(this, value, secondary = true))
        root.addView(HostUi.button(this, "Choose a picture", true).apply { setOnClickListener { pick() } })
        HostUi.screen(this, root)
    }

    private fun choose(opened: Bitmap) {
        picture = opened
        val root = HostUi.column(this)
        root.addView(HostUi.headline(this, "Copy text", 28f))
        root.addView(HostUi.text(this, "Drag over the part to read.", secondary = true))
        val area = AreaView(this, opened)
        root.addView(area, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f))
        val read = HostUi.button(this, "Read text", true).apply { tag = "read-text" }
        read.setOnClickListener {
            read.isEnabled = false
            read.text = "Reading…"
            recognize(opened, area.area()) { found, waiting ->
                read.isEnabled = true
                read.text = "Read text"
                val problem = when {
                    waiting -> "Getting the reader ready. Try again in a minute."
                    found == null -> "Could not read it. Try again."
                    found.isBlank() -> "No text there."
                    else -> return@recognize preview(found)
                }
                Toast.makeText(this, problem, Toast.LENGTH_LONG).show()
            }
        }
        root.addView(read, wide(12))
        root.addView(HostUi.button(this, "Another picture").apply { setOnClickListener { pick() } }, wide(8))
        HostUi.screen(this, root)
    }

    private fun recognize(whole: Bitmap, area: Rect, done: (String?, Boolean) -> Unit) {
        val part = Bitmap.createBitmap(whole, area.left, area.top, area.width(), area.height())
        val reader = runCatching { TextRecognition.getClient(TextRecognizerOptions.DEFAULT_OPTIONS) }.getOrNull() ?: return done(null, false)
        reader.process(InputImage.fromBitmap(part, 0)).addOnCompleteListener { task ->
            reader.close()
            // Until Google Play services has fetched the model, it answers "unavailable".
            val waiting = (task.exception as? MlKitException)?.errorCode == MlKitException.UNAVAILABLE
            if (!closed) done(if (task.isSuccessful) task.result.text else null, waiting)
        }
    }

    private fun preview(found: String) {
        HostUi.sheet(this) { panel, close ->
            panel.addView(HostUi.headline(this, "Check the text", 28f))
            val text = EditText(this).apply {
                tag = "found-text"
                setText(found)
                textSize = 16f
                maxLines = 12
                contentDescription = "Text found in the picture"
                setTextColor(getColor(R.color.beacon_text))
            }
            panel.addView(text, wide(4))
            panel.addView(HostUi.button(this, "Copy", true).apply {
                tag = "copy-text"
                setOnClickListener {
                    getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("Text", text.text.toString()))
                    close()
                }
            }, wide(12))
        }.show()
    }

    private fun wide(top: Int) = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply { topMargin = HostUi.dp(this@ReadTextActivity, top) }

    companion object {
        private const val REQUEST_PICK = 4312
        private const val MOST_PIXELS = 12_000_000L

        /** Halves a picture until it fits in memory comfortably; a phone or 4K screenshot is read at full size. */
        fun sampleSize(width: Int, height: Int): Int {
            var sample = 1
            while (width.toLong() / sample * (height.toLong() / sample) > MOST_PIXELS) sample *= 2
            return sample
        }
    }
}

/** The picture with the marked part bright and the rest dimmed. Nothing marked means all of it. */
private class AreaView(context: Context, private val picture: Bitmap) : View(context) {
    private val shown = RectF()
    private var marked: RectF? = null
    private var startX = 0f
    private var startY = 0f
    private val smooth = Paint(Paint.FILTER_BITMAP_FLAG)
    private val dim = Paint().apply { color = 0x99000000.toInt() }
    private val edge = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = 3 * resources.displayMetrics.density
        color = context.getColor(R.color.beacon_green)
    }

    init {
        tag = "read-area"
        contentDescription = "The picture. All of it is read unless you mark a part."
        minimumHeight = (220 * resources.displayMetrics.density).toInt()
    }

    override fun onSizeChanged(width: Int, height: Int, oldWidth: Int, oldHeight: Int) {
        val scale = min(width.toFloat() / picture.width, height.toFloat() / picture.height)
        val left = (width - picture.width * scale) / 2
        shown.set(left, 0f, left + picture.width * scale, picture.height * scale)
        marked = null
    }

    override fun onDraw(canvas: Canvas) {
        canvas.drawBitmap(picture, null, shown, smooth)
        val part = marked ?: return
        canvas.save()
        canvas.clipOutRect(part)
        canvas.drawRect(shown, dim)
        canvas.restore()
        canvas.drawRect(part, edge)
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        val x = event.x.coerceIn(shown.left, shown.right)
        val y = event.y.coerceIn(shown.top, shown.bottom)
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                parent.requestDisallowInterceptTouchEvent(true)
                startX = x
                startY = y
                marked = null
            }
            MotionEvent.ACTION_MOVE -> marked = RectF(min(startX, x), min(startY, y), max(startX, x), max(startY, y))
            // A tap, or a mark too small to hold a letter, means the whole picture again.
            MotionEvent.ACTION_UP -> {
                if (marked?.let { min(it.width(), it.height()) < 12 * resources.displayMetrics.density } == true) marked = null
                performClick()
            }
        }
        invalidate()
        return true
    }

    override fun performClick(): Boolean = super.performClick()

    /** The marked part in the picture's own pixels; ML Kit needs at least 32 each way. */
    fun area(): Rect {
        val part = marked ?: return Rect(0, 0, picture.width, picture.height)
        val scale = picture.width / shown.width()
        val left = ((part.left - shown.left) * scale).toInt().coerceIn(0, max(0, picture.width - 32))
        val top = ((part.top - shown.top) * scale).toInt().coerceIn(0, max(0, picture.height - 32))
        return Rect(
            left,
            top,
            max((part.right - shown.left) * scale, left + 32f).toInt().coerceAtMost(picture.width),
            max((part.bottom - shown.top) * scale, top + 32f).toInt().coerceAtMost(picture.height),
        )
    }
}
