package com.beaconremote.host

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.provider.OpenableColumns

/**
 * The person picks the one file the owner's page asked this phone to send straight to another of their devices
 * (ADR 0119). It shows only the system picker. Cancelling it ends that copy; nothing is read before a connection to the
 * other device is proven.
 */
class PickToSendActivity : Activity() {
    private val link get() = intent.getStringExtra(EXTRA_LINK)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (savedInstanceState != null) return
        if (link == null) return finish()
        @Suppress("DEPRECATION")
        startActivityForResult(
            Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*")
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION),
            REQUEST_PICK,
        )
    }

    @Deprecated("Uses the platform result API the host app already targets")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        val link = link ?: return finish()
        val uri = data?.data
        if (requestCode != REQUEST_PICK) return finish()
        if (resultCode != RESULT_OK || uri == null) {
            Copies.notPicked(link)
            return finish()
        }
        // The picker's read grant ends with this activity: the copy may need a day and several attempts.
        runCatching { contentResolver.takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION) }
        val (name, size) = described(uri)
        if (name == null || size == null) Copies.notPicked(link) else Copies.picked(link, uri.toString(), name, size)
        finish()
    }

    /** Its name and size as the provider says them; null when it does not. */
    private fun described(uri: Uri): Pair<String?, Long?> = runCatching {
        contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)?.use { row ->
            if (!row.moveToFirst()) return@use null to null
            val name = row.getString(0)?.takeIf { it.isNotBlank() }
            val size = if (row.isNull(1)) null else row.getLong(1).takeIf { it >= 0 }
            name to size
        } ?: (null to null)
    }.getOrDefault(null to null)

    companion object {
        const val EXTRA_LINK = "link"
        private const val REQUEST_PICK = 4312
    }
}

/** A file picked on this phone, read through the provider that holds it. */
class PickedSource(
    private val context: android.content.Context,
    private val uri: Uri,
    override val name: String,
    override val size: Long,
) : CopySource {
    override val modified: Long? = null

    override fun open(): java.io.InputStream =
        context.contentResolver.openInputStream(uri) ?: throw java.io.IOException("The file cannot be opened")
}
