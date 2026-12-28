package com.beaconremote.host

import android.app.Activity
import android.app.Instrumentation
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Typeface
import android.os.Bundle
import android.os.SystemClock
import com.google.android.gms.tasks.Tasks
import com.google.mlkit.vision.common.InputImage
import com.google.mlkit.vision.text.TextRecognition
import com.google.mlkit.vision.text.latin.TextRecognizerOptions

/** Measures the text reader on drawn text of known content: share of right characters and time per picture. */
class ReadTextBenchmark : Instrumentation() {
    private val lines = listOf(
        "The quick brown fox jumps over the lazy dog.",
        "Error 0x80070005: Access is denied.",
        "C:\\Users\\Public\\Documents\\report-2026.txt",
        "Invoice 10482 due 14 January, total 1,284.50",
        "sudo systemctl restart nginx.service",
        "Straße, café, naïve, über, año",
    )

    override fun onCreate(arguments: Bundle?) { super.onCreate(arguments); start() }

    override fun onStart() {
        val result = Bundle()
        val reader = TextRecognition.getClient(TextRecognizerOptions.DEFAULT_OPTIONS)
        for (size in listOf(12f, 16f, 24f, 40f)) for ((name, ink, paper) in listOf(
            Triple("dark on light", Color.BLACK, Color.WHITE),
            Triple("light on dark", Color.rgb(212, 212, 212), Color.rgb(30, 30, 30)),
            Triple("faint", Color.rgb(150, 150, 150), Color.WHITE),
        )) {
            val picture = draw(size, ink, paper)
            Tasks.await(reader.process(InputImage.fromBitmap(picture, 0)))
            val times = List(5) {
                val begin = SystemClock.elapsedRealtimeNanos()
                Tasks.await(reader.process(InputImage.fromBitmap(picture, 0)))
                (SystemClock.elapsedRealtimeNanos() - begin) / 1e6
            }.sorted()
            val found = Tasks.await(reader.process(InputImage.fromBitmap(picture, 0))).text
            val wanted = lines.joinToString("\n")
            val right = 100.0 * (1 - distance(wanted, found).toDouble() / wanted.length)
            result.putString("%02d px, %s".format(size.toInt(), name), "%.1f%% right, %.0f ms".format(right, times[2]))
        }
        finish(Activity.RESULT_OK, result)
    }

    private fun draw(size: Float, ink: Int, paper: Int): Bitmap {
        val picture = Bitmap.createBitmap(1080, 700, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(picture).apply { drawColor(paper) }
        val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = ink; textSize = size; typeface = Typeface.SANS_SERIF }
        lines.forEachIndexed { index, line -> canvas.drawText(line, 30f, 60f + index * size * 2, paint) }
        return picture
    }

    private fun distance(a: String, b: String): Int {
        var row = IntArray(b.length + 1) { it }
        for (i in 1..a.length) {
            val next = IntArray(b.length + 1)
            next[0] = i
            for (j in 1..b.length) next[j] = minOf(next[j - 1] + 1, row[j] + 1, row[j - 1] + if (a[i - 1] == b[j - 1]) 0 else 1)
            row = next
        }
        return row[b.length]
    }
}
