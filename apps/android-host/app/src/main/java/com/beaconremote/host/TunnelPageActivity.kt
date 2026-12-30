package com.beaconremote.host

import android.annotation.SuppressLint
import android.app.Activity
import android.content.res.Configuration
import android.graphics.Bitmap
import android.net.http.SslError
import android.os.Bundle
import android.text.InputType
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.webkit.CookieManager
import android.webkit.HttpAuthHandler
import android.webkit.RenderProcessGoneDetail
import android.webkit.SslErrorHandler
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebStorage
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import java.net.URI

/** What "Open page" asks for (ADR 0082): the port of an open tunnel, and whether its page speaks HTTPS. */
data class TunnelPage(val port: Int, val secure: Boolean) {
    val address get() = "${if (secure) "https" else "http"}://127.0.0.1:$port/"

    /** Only what comes through this tunnel is shown. */
    fun holds(url: String): Boolean {
        val uri = runCatching { URI(url) }.getOrNull() ?: return false
        return uri.scheme in listOf("http", "https") && uri.host == "127.0.0.1" && uri.port == port
    }

    companion object {
        fun parse(text: String): TunnelPage? {
            val found = Regex("beaconremote://tunnel/?\\?page=(\\d{4,5})&secure=([01])").matchEntire(text) ?: return null
            val port = found.groupValues[1].toInt().takeIf { it in 1024..65535 } ?: return null
            return TunnelPage(port, found.groupValues[2] == "1")
        }
    }
}

/**
 * A tunnel's page, over the browser. The browser under it stays visible to Android, and so the page of Beacon Remote that
 * carries the tunnel keeps running: Chrome freezes a tab one minute after another one covers it. It shows this tunnel only,
 * leaves nothing behind and closes with the tunnel.
 */
class TunnelPageActivity : Activity() {
    private var web: WebView? = null
    private lateinit var page: TunnelPage
    private val watch = { if (page.port !in TunnelService.open) finish() }

    @SuppressLint("SetJavaScriptEnabled")
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val asked = TunnelPage(intent.getIntExtra(PORT, 0), intent.getBooleanExtra(SECURE, false))
        page = asked
        if (asked.port !in TunnelService.open) return finish()
        TunnelService.watchers += watch
        forget()

        val title = HostUi.text(this, "127.0.0.1:${asked.port}", 16f, bold = true).apply {
            isSingleLine = true
            setPadding(0, 0, 0, 0)
            tag = "tunnel-address"
        }
        val silent = HostUi.text(this, "The device did not answer.", secondary = true).apply {
            gravity = Gravity.CENTER
            visibility = View.GONE
        }
        val web = WebView(this).apply {
            settings.javaScriptEnabled = true
            settings.domStorageEnabled = true
            settings.useWideViewPort = true
            settings.loadWithOverviewMode = true
            settings.builtInZoomControls = true
            settings.displayZoomControls = false
            settings.allowFileAccess = false
            settings.allowContentAccess = false
            webViewClient = Client(title, silent)
            webChromeClient = WebChromeClient()
        }
        this.web = web
        val bar = LinearLayout(this).apply {
            gravity = Gravity.CENTER_VERTICAL
            setPadding(HostUi.dp(this@TunnelPageActivity, 16), HostUi.dp(this@TunnelPageActivity, 4), HostUi.dp(this@TunnelPageActivity, 8), HostUi.dp(this@TunnelPageActivity, 4))
            addView(title, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
            addView(HostUi.link(this@TunnelPageActivity, "Reload").apply { setOnClickListener { web.reload() } })
            addView(HostUi.link(this@TunnelPageActivity, "Close").apply { setOnClickListener { finish() } })
        }
        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(getColor(R.color.beacon_background))
            addView(bar)
            addView(silent, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f))
            addView(web, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f))
        }
        WindowCompat.setDecorFitsSystemWindows(window, false)
        val light = resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK != Configuration.UI_MODE_NIGHT_YES
        WindowCompat.getInsetsController(window, root).isAppearanceLightStatusBars = light
        ViewCompat.setOnApplyWindowInsetsListener(root) { view, insets ->
            val edge = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout() or WindowInsetsCompat.Type.ime())
            view.setPadding(edge.left, edge.top, edge.right, edge.bottom)
            WindowInsetsCompat.CONSUMED
        }
        setContentView(root)
        web.loadUrl(asked.address)
    }

    @Deprecated("The platform's Back, as elsewhere in this app")
    @Suppress("DEPRECATION")
    override fun onBackPressed() {
        val web = web
        if (web != null && web.canGoBack()) web.goBack() else super.onBackPressed()
    }

    override fun onDestroy() {
        TunnelService.watchers -= watch
        web?.let {
            (it.parent as? ViewGroup)?.removeView(it)
            it.clearCache(true)
            it.destroy()
            forget()
        }
        web = null
        super.onDestroy()
    }

    /** Every tunnel is 127.0.0.1 here, so what one device's page stored would be sent to the next. */
    private fun forget() {
        CookieManager.getInstance().removeAllCookies(null)
        WebStorage.getInstance().deleteAllData()
    }

    private inner class Client(private val title: TextView, private val silent: View) : WebViewClient() {
        private var failed = false

        /** The person accepted this page's certificate, for as long as it is open. */
        private var trusted = false
        private var asking = false

        override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
            if (!request.isForMainFrame) return request.url.scheme !in listOf("http", "https")
            if (page.holds(request.url.toString())) return false
            Toast.makeText(this@TunnelPageActivity, "That address is outside this tunnel.", Toast.LENGTH_LONG).show()
            return true
        }

        override fun onPageStarted(view: WebView, url: String, favicon: Bitmap?) {
            title.text = url.substringAfter("://").trimEnd('/')
            failed = false
        }

        override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) {
            if (request.isForMainFrame) failed = true
        }

        override fun onPageFinished(view: WebView, url: String) {
            silent.visibility = if (failed) View.VISIBLE else View.GONE
            view.visibility = if (failed) View.GONE else View.VISIBLE
        }

        /** A device's own certificate never names 127.0.0.1, so a person decides, as in a browser. */
        override fun onReceivedSslError(view: WebView, handler: SslErrorHandler, error: SslError) {
            if (!page.holds(error.url) || asking) return handler.cancel()
            if (trusted) return handler.proceed()
            asking = true
            var answered = false
            HostUi.sheet(this@TunnelPageActivity) { panel, close ->
                panel.addView(HostUi.headline(this@TunnelPageActivity, "Certificate not verified", 24f))
                panel.addView(HostUi.text(this@TunnelPageActivity, "Common for routers and other devices. Open it only if you know this device.", secondary = true))
                panel.addView(HostUi.button(this@TunnelPageActivity, "Open anyway", true).apply {
                    setOnClickListener {
                        answered = true
                        trusted = true
                        handler.proceed()
                        close()
                    }
                }, wide())
                panel.addView(HostUi.button(this@TunnelPageActivity, "Cancel").apply { setOnClickListener { close() } }, wide())
            }.apply {
                setOnDismissListener {
                    asking = false
                    if (!answered) {
                        handler.cancel()
                        finish()
                    }
                }
            }.show()
        }

        override fun onReceivedHttpAuthRequest(view: WebView, handler: HttpAuthHandler, host: String, realm: String) {
            if (host != "127.0.0.1") return handler.cancel()
            var answered = false
            HostUi.sheet(this@TunnelPageActivity) { panel, close ->
                panel.addView(HostUi.headline(this@TunnelPageActivity, "Sign in to this device", 24f))
                val name = field("Username", InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS)
                val password = field("Password", InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD)
                panel.addView(name, wide())
                panel.addView(password, wide())
                val signIn = {
                    answered = true
                    handler.proceed(name.text.toString(), password.text.toString())
                    close()
                }
                password.setOnEditorActionListener { _, _, _ -> signIn(); true }
                panel.addView(HostUi.button(this@TunnelPageActivity, "Sign in", true).apply { setOnClickListener { signIn() } }, wide())
            }.apply { setOnDismissListener { if (!answered) handler.cancel() } }.show()
        }

        /** The page's own process ended. Unhandled, it would take this app and anything it shares with it. */
        override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
            finish()
            return true
        }
    }

    private fun field(label: String, type: Int) = EditText(this).apply {
        hint = label
        inputType = type
        textSize = 16f
        setTextColor(getColor(R.color.beacon_text))
    }

    private fun wide() = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply {
        topMargin = HostUi.dp(this@TunnelPageActivity, 10)
    }

    companion object {
        const val PORT = "port"
        const val SECURE = "secure"
    }
}
