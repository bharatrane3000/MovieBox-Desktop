package com.moviebox.tv

import android.annotation.SuppressLint
import android.app.AlertDialog
import android.graphics.Bitmap
import android.graphics.Color
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.SystemClock
import android.view.Gravity
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.view.WindowManager
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.Button
import android.widget.FrameLayout
import android.widget.HorizontalScrollView
import android.widget.LinearLayout
import android.widget.TextView
import androidx.activity.OnBackPressedCallback
import androidx.appcompat.app.AppCompatActivity
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import java.io.ByteArrayInputStream

class WebSiteActivity : AppCompatActivity() {

    companion object {
        const val EXTRA_URL = "site_url"
        const val EXTRA_TITLE = "site_title"

        private val AD_HOST_SUFFIXES = arrayOf(
            "googletagmanager.com",
            "google-analytics.com",
            "doubleclick.net",
            "googlesyndication.com",
            "googleadservices.com",
            "cloudflareinsights.com",
            "popads.net",
            "popcash.net",
            "acscdn.com",
            "adsterra.com",
            "effectivegatecpm.com",
            "profitablegatecpm.com",
            "highperformanceformat.com",
            "onclickalgo.com",
            "monetag.com",
            "alwingulla.com",
            "tsyndicate.com",
            "exoclick.com",
            "juicyads.com",
            "hilltopads.net",
            "adtng.com",
            "pemsrv.com",
            "realsrv.com",
            "trafficjunky.net",
            "histats.com",
            "amung.us",
            "propellerads.com",
            "s0-greate.net",
            "greate.net",
        )

        private val ALLOWED_TOP_LEVEL_HOSTS = arrayOf(
            "hdplay4u.net",
            "helloanime.in",
            "helloanime.cc.cd",
            "helloanime.ccwu.cc",
            "helloanime.us.ci",
            "blakitehindifandubbed.blogspot.com",
        )

        private val ALLOWED_EMBED_HOSTS = arrayOf(
            "hdplay4u.net",
            "helloanime.in",
            "helloanime.cc.cd",
            "helloanime.ccwu.cc",
            "helloanime.us.ci",
            "blakitehindifandubbed.blogspot.com",
            "blakiteapi.xyz",
            "rubyvidhub.com",
        )

        private val ALLOWED_SCRIPT_HOSTS = arrayOf(
            "cdn.jsdelivr.net",
            "cdnjs.cloudflare.com",
            "ajax.googleapis.com",
            "www.blogger.com",
            "apis.google.com",
        )

        private fun hostMatchesSuffix(host: String, suffix: String): Boolean {
            return host.equals(suffix, ignoreCase = true) ||
                host.endsWith(".$suffix", ignoreCase = true)
        }

        private fun hostMatchesAny(host: String, suffixes: Array<String>): Boolean {
            return suffixes.any { hostMatchesSuffix(host, it) }
        }

        fun isAllowedTopLevelUri(uri: Uri?): Boolean {
            val u = uri ?: return false
            val host = u.host ?: return false
            return u.scheme.equals("https", ignoreCase = true) && hostMatchesAny(host, ALLOWED_TOP_LEVEL_HOSTS)
        }
    }

    private lateinit var toolbar: LinearLayout
    private lateinit var webView: WebView
    private lateinit var cursorView: TvCursorView
    private lateinit var fullscreenContainer: FrameLayout
    private lateinit var titleLabel: TextView
    private lateinit var adBlockLabel: TextView
    private lateinit var btnBackApp: Button
    private lateinit var btnCursorMode: Button

    private var customView: View? = null
    private var customViewCallback: WebChromeClient.CustomViewCallback? = null
    private var homeUrl: String = "https://hdplay4u.net/"
    private var blockedCount: Int = 0
    private var cursorMode: Boolean = true
    private var toolbarFocused: Boolean = false

    @SuppressLint("SetJavaScriptEnabled")
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)

        val targetUrl = intent.getStringExtra(EXTRA_URL) ?: "https://hdplay4u.net/"
        val siteLabel = intent.getStringExtra(EXTRA_TITLE) ?: "Web Viewer"
        val parsed = Uri.parse(targetUrl)
        homeUrl = "https://${parsed.host ?: "hdplay4u.net"}/"

        val root = FrameLayout(this).apply {
            setBackgroundColor(Color.parseColor("#090C12"))
        }

        val mainCol = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
        }
        WindowCompat.setDecorFitsSystemWindows(window, true)
        ViewCompat.setOnApplyWindowInsetsListener(mainCol) { v, insets ->
            val bars = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout())
            v.setPadding(bars.left, bars.top, bars.right, bars.bottom)
            insets
        }

        val isTvDevice = NativeServer.detectIsTv(applicationContext)
        cursorMode = isTvDevice

        toolbar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setBackgroundColor(Color.parseColor("#0F1420"))
            setPadding(14, 8, 14, 8)
        }

        fun mkBtn(label: String, accent: Boolean = false, onClick: () -> Unit): Button {
            return Button(this).apply {
                text = label
                textSize = 13f
                isAllCaps = false
                setTextColor(Color.WHITE)
                setBackgroundResource(R.drawable.focus_pill_bg)
                setPadding(18, 8, 18, 8)
                isFocusable = true
                if (accent) {
                    setTextColor(Color.parseColor("#FFE4E6"))
                }
                setOnClickListener { onClick() }
            }
        }

        btnBackApp = mkBtn("← MultiCinema", accent = true) { finish() }
        val btnBackPage = mkBtn("‹ Back") {
            if (webView.canGoBack()) webView.goBack()
        }
        val btnHome = mkBtn("⌂ Home") {
            webView.loadUrl(homeUrl)
        }
        val btnReload = mkBtn("↻ Reload") {
            webView.reload()
        }
        btnCursorMode = mkBtn(if (cursorMode) "🖱 Cursor" else "↕ Scroll") {
            cursorMode = !cursorMode
            cursorView.cursorActive = cursorMode
            cursorView.invalidate()
            btnCursorMode.text = if (cursorMode) "🖱 Cursor" else "↕ Scroll"
        }
        if (!isTvDevice) {
            btnCursorMode.visibility = View.GONE
        }

        titleLabel = TextView(this).apply {
            text = siteLabel
            textSize = 13.5f
            setTextColor(Color.parseColor("#BAC4D6"))
            setPadding(14, 0, 10, 0)
            maxLines = 1
        }
        adBlockLabel = TextView(this).apply {
            text = "🛡 AdBlock On (0 blocked)"
            textSize = 12f
            setTextColor(Color.parseColor("#4ADE80"))
            setPadding(10, 0, 4, 0)
        }

        val btnGroup = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        val buttons = listOf(btnBackApp, btnBackPage, btnHome, btnReload, btnCursorMode)
        buttons.forEachIndexed { idx, b ->
            btnGroup.addView(
                b,
                LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.WRAP_CONTENT,
                    LinearLayout.LayoutParams.WRAP_CONTENT
                ).apply {
                    if (idx > 0) marginStart = 8
                }
            )
        }
        val btnScroller = HorizontalScrollView(this).apply {
            isHorizontalScrollBarEnabled = false
            addView(btnGroup)
        }
        if (isTvDevice) {
            toolbar.addView(btnScroller)
            toolbar.addView(titleLabel, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
            toolbar.addView(adBlockLabel)
        } else {
            toolbar.addView(btnScroller, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
            toolbar.addView(adBlockLabel)
        }

        val webContainer = FrameLayout(this)

        webView = WebView(this).apply {
            setBackgroundColor(Color.parseColor("#090C12"))
            isFocusable = true
            isFocusableInTouchMode = true
            settings.apply {
                javaScriptEnabled = true
                domStorageEnabled = true
                useWideViewPort = true
                loadWithOverviewMode = true
                mediaPlaybackRequiresUserGesture = false
                setSupportZoom(!isTvDevice)
                builtInZoomControls = !isTvDevice
                displayZoomControls = false
                setSupportMultipleWindows(false)
                javaScriptCanOpenWindowsAutomatically = false
                mixedContentMode = WebSettings.MIXED_CONTENT_COMPATIBILITY_MODE
            }
            webViewClient = object : WebViewClient() {
                private var dnsDialogShownForLoad = false

                override fun onPageStarted(view: WebView?, url: String?, favicon: Bitmap?) {
                    super.onPageStarted(view, url, favicon)
                    dnsDialogShownForLoad = false
                }

                override fun shouldInterceptRequest(
                    view: WebView?,
                    request: WebResourceRequest?,
                ): WebResourceResponse? {
                    val uri = request?.url ?: return super.shouldInterceptRequest(view, request)
                    if (shouldBlockSiteResource(uri, request)) {
                        incrementBlocked()
                        return WebResourceResponse("text/plain", "utf-8", ByteArrayInputStream(ByteArray(0)))
                    }
                    return super.shouldInterceptRequest(view, request)
                }

                override fun shouldOverrideUrlLoading(view: WebView?, request: WebResourceRequest?): Boolean {
                    val uri = request?.url ?: return false
                    if (uri.toString().equals("about:blank", ignoreCase = true)) return false
                    if (!isAllowedTopLevelUri(uri)) {
                        incrementBlocked()
                        return true
                    }
                    return false
                }

                override fun onReceivedError(
                    view: WebView?,
                    request: WebResourceRequest?,
                    error: WebResourceError?,
                ) {
                    super.onReceivedError(view, request, error)
                    val isHostLookup = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                        error?.errorCode == ERROR_HOST_LOOKUP
                    } else {
                        false
                    }
                    if (request?.isForMainFrame == true &&
                        isHostLookup &&
                        !dnsDialogShownForLoad &&
                        !isFinishing &&
                        !isDestroyed
                    ) {
                        dnsDialogShownForLoad = true
                        AlertDialog.Builder(this@WebSiteActivity)
                            .setTitle("DNS Lookup Blocked")
                            .setMessage(
                                "Your mobile/Wi-Fi DNS blocked ${request.url?.host ?: siteLabel}.\n\n" +
                                    "Fix for Embedded Sites:\n" +
                                    "Open Android Settings -> Network -> Private DNS and set \"dns.google\".\n\n" +
                                    "Note: MultiCinema's Movies, WatchAnimeWorld & HelloAnime tabs already use built-in DoH DNS."
                            )
                            .setPositiveButton("Retry") { _, _ -> view?.reload() }
                            .setNegativeButton("Close", null)
                            .show()
                    }
                }

                override fun onPageFinished(view: WebView?, url: String?) {
                    super.onPageFinished(view, url)
                    view?.evaluateJavascript(
                        "window.open=function(){return null;};",
                        null
                    )
                }
            }

            webChromeClient = object : WebChromeClient() {
                override fun onReceivedTitle(view: WebView?, title: String?) {
                    titleLabel.text = title?.takeIf { it.isNotBlank() } ?: siteLabel
                }

                override fun onShowCustomView(view: View?, callback: CustomViewCallback?) {
                    if (customView != null) {
                        callback?.onCustomViewHidden()
                        return
                    }
                    customView = view
                    customViewCallback = callback
                    toolbar.visibility = View.GONE
                    fullscreenContainer.visibility = View.VISIBLE
                    fullscreenContainer.addView(
                        view,
                        FrameLayout.LayoutParams(
                            FrameLayout.LayoutParams.MATCH_PARENT,
                            FrameLayout.LayoutParams.MATCH_PARENT
                        )
                    )
                    WindowCompat.setDecorFitsSystemWindows(window, false)
                    WindowInsetsControllerCompat(window, window.decorView)
                        .hide(WindowInsetsCompat.Type.systemBars())
                }

                override fun onHideCustomView() {
                    val view = customView ?: return
                    fullscreenContainer.removeView(view)
                    fullscreenContainer.visibility = View.GONE
                    customView = null
                    customViewCallback?.onCustomViewHidden()
                    customViewCallback = null
                    toolbar.visibility = View.VISIBLE
                    WindowCompat.setDecorFitsSystemWindows(window, true)
                }
            }
        }

        cursorView = TvCursorView(this).apply {
            cursorActive = cursorMode
            isFocusable = false
            isClickable = false
        }

        webContainer.addView(
            webView,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT
            )
        )
        webContainer.addView(
            cursorView,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT
            )
        )

        mainCol.addView(
            toolbar,
            LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
            )
        )
        mainCol.addView(
            webContainer,
            LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                0,
                1f
            )
        )

        fullscreenContainer = FrameLayout(this).apply {
            setBackgroundColor(Color.BLACK)
            visibility = View.GONE
        }

        root.addView(
            mainCol,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT
            )
        )
        root.addView(
            fullscreenContainer,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT
            )
        )
        setContentView(root)

        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {
                if (customView != null) {
                    webView.webChromeClient?.onHideCustomView()
                    return
                }
                if (webView.canGoBack()) {
                    webView.goBack()
                    return
                }
                finish()
            }
        })

        webView.loadUrl(targetUrl)
    }

    private fun incrementBlocked() {
        runOnUiThread {
            blockedCount++
            adBlockLabel.text = "🛡 AdBlock On ($blockedCount blocked)"
        }
    }

    private fun shouldBlockSiteResource(uri: Uri, request: WebResourceRequest): Boolean {
        val host = uri.host ?: return false
        if (hostMatchesAny(host, AD_HOST_SUFFIXES)) return true

        val pathLower = (uri.path ?: "").lowercase()
        val accept = request.requestHeaders["Accept"]?.lowercase() ?: ""
        val isScript = pathLower.endsWith(".js") || pathLower.contains(".js?") || accept.contains("javascript")

        if (hostMatchesSuffix(host, "cloudfront.net") &&
            (uri.toString().contains("lzcod=", ignoreCase = true) || isScript)
        ) {
            return true
        }

        val allowedEmbed = hostMatchesAny(host, ALLOWED_EMBED_HOSTS)
        if (isScript) {
            return !allowedEmbed && !hostMatchesAny(host, ALLOWED_SCRIPT_HOSTS)
        }

        if (request.isForMainFrame) {
            return !allowedEmbed && !uri.toString().equals("about:blank", ignoreCase = true)
        }

        return false
    }

    private fun injectTapAtCursor() {
        cursorView.ensureCentered()
        val x = cursorView.cursorX
        val y = cursorView.cursorY
        val downTime = SystemClock.uptimeMillis()
        val down = MotionEvent.obtain(downTime, downTime, MotionEvent.ACTION_DOWN, x, y, 0)
        val up = MotionEvent.obtain(downTime, downTime + 45L, MotionEvent.ACTION_UP, x, y, 0)
        webView.dispatchTouchEvent(down)
        webView.dispatchTouchEvent(up)
        down.recycle()
        up.recycle()
    }

    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        if (customView != null) {
            return super.dispatchKeyEvent(event)
        }

        val focusedInToolbar = toolbar.hasFocus()
        if (focusedInToolbar) {
            toolbarFocused = true
            if (event.action == KeyEvent.ACTION_DOWN && event.keyCode == KeyEvent.KEYCODE_DPAD_DOWN) {
                toolbarFocused = false
                webView.requestFocus()
                cursorView.cursorActive = cursorMode
                cursorView.invalidate()
                return true
            }
            return super.dispatchKeyEvent(event)
        }
        toolbarFocused = false

        if (cursorMode && event.action == KeyEvent.ACTION_DOWN) {
            val step = if (event.repeatCount > 2) 42f else 22f
            when (event.keyCode) {
                KeyEvent.KEYCODE_DPAD_LEFT -> {
                    cursorView.moveBy(-step, 0f)
                    return true
                }
                KeyEvent.KEYCODE_DPAD_RIGHT -> {
                    cursorView.moveBy(step, 0f)
                    return true
                }
                KeyEvent.KEYCODE_DPAD_UP -> {
                    val hitTop = cursorView.moveBy(0f, -step)
                    if (cursorView.cursorY < cursorView.height * 0.14f) {
                        webView.scrollBy(0, -140)
                    }
                    if (hitTop && webView.scrollY <= 0) {
                        toolbarFocused = true
                        btnBackApp.requestFocus()
                    }
                    return true
                }
                KeyEvent.KEYCODE_DPAD_DOWN -> {
                    cursorView.moveBy(0f, step)
                    if (cursorView.cursorY > cursorView.height * 0.86f) {
                        webView.scrollBy(0, 140)
                    }
                    return true
                }
                KeyEvent.KEYCODE_DPAD_CENTER, KeyEvent.KEYCODE_ENTER -> {
                    injectTapAtCursor()
                    return true
                }
                KeyEvent.KEYCODE_MENU -> {
                    toolbarFocused = true
                    btnBackApp.requestFocus()
                    return true
                }
            }
        } else if (!cursorMode && event.action == KeyEvent.ACTION_DOWN) {
            when (event.keyCode) {
                KeyEvent.KEYCODE_DPAD_UP -> {
                    if (webView.scrollY <= 0) {
                        btnBackApp.requestFocus()
                    } else {
                        webView.scrollBy(0, -180)
                    }
                    return true
                }
                KeyEvent.KEYCODE_DPAD_DOWN -> {
                    webView.scrollBy(0, 180)
                    return true
                }
            }
        }

        return super.dispatchKeyEvent(event)
    }

    override fun onDestroy() {
        webView.loadUrl("about:blank")
        webView.destroy()
        super.onDestroy()
    }
}
