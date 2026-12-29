package com.beaconremote.host

import java.io.IOException
import java.io.PrintWriter
import java.io.StringWriter
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

class CrashReportsTest {
    private val before = Thread.getDefaultUncaughtExceptionHandler()
    private val error = IllegalStateException("private words", IOException("/sdcard/private-file.txt"))

    @After fun restore() = Thread.setDefaultUncaughtExceptionHandler(before)

    private fun print(error: Throwable) = StringWriter().also { error.printStackTrace(PrintWriter(it)) }.toString()

    @Test fun `a report keeps the kind and place of an error and none of its words`() {
        val report = CrashReports.Report.of(error)
        assertEquals("java.lang.IllegalStateException", report.message)
        assertEquals("java.io.IOException", report.cause?.message)
        assertTrue(error.stackTrace.contentEquals(report.stackTrace))
        assertFalse(print(report).contains("private"))
    }

    /** From 21.1.0 Google's library uploads a copy of the app's memory (the screen, keys) when that runs out. */
    @Test fun `the library cannot upload the app's memory`() {
        val library = java.util.zip.ZipFile(java.io.File(com.google.firebase.crashlytics.FirebaseCrashlytics::class.java.protectionDomain!!.codeSource.location.toURI()))
        library.use { zip ->
            val classes = zip.entries().asSequence().filter { "/crashlytics/" in it.name && it.name.endsWith(".class") }.toList()
            assertTrue(classes.size > 100)
            for (entry in classes) {
                val code = String(zip.getInputStream(entry).readBytes(), Charsets.ISO_8859_1).lowercase()
                assertFalse(entry.name, "heapdump" in code || "heap dump" in code || "hprof" in code || "profilingmanager" in code)
            }
        }
    }

    @Test fun `errors that cause each other come to an end`() {
        val first = RuntimeException("a")
        first.initCause(RuntimeException("b", first))
        CrashReports.Report.of(first)
    }

    @Test fun `Google's handler gets the report and Android's the error itself`() = crash(on = true)

    @Test fun `while reports are off only Android's handler hears of a crash`() = crash(on = false)

    private fun crash(on: Boolean) {
        var android: Throwable? = null
        var google: Throwable? = null
        Thread.setDefaultUncaughtExceptionHandler { _, e -> android = e }
        CrashReports.guard({ on }) {
            val next = Thread.getDefaultUncaughtExceptionHandler()!!
            Thread.setDefaultUncaughtExceptionHandler { t, e -> google = e; next.uncaughtException(t, e) }
        }
        Thread.getDefaultUncaughtExceptionHandler()!!.uncaughtException(Thread.currentThread(), error)
        assertEquals(on, google != null)
        google?.let { assertFalse(print(it).contains("private")) }
        assertSame(error, android)
    }
}
