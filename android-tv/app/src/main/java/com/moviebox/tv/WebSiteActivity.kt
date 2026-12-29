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
import okhttp3.OkHttpClient
import okhttp3.Request
import java.io.ByteArrayInputStream
import java.util.concurrent.TimeUnit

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
    private var defaultWebUa: String = ""
    private val siteHttpClient by lazy {
        OkHttpClient.Builder()
            .dns(MultiCinemaDns)
            .connectTimeout(8, TimeUnit.SECONDS)
            .readTimeout(25, TimeUnit.SECONDS)
            .followRedirects(true)
            .followSslRedirects(true)
            .build()
    }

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
                defaultWebUa = userAgentString ?: ""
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
                    if (shouldProxySubRequest(uri, request)) {
                        proxyThroughDoH(uri, request)?.let { return it }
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

    private fun findHeaderIgnoreCase(headers: Map<String, String>?, name: String): String? {
        if (headers == null) return null
        return headers.entries.firstOrNull { it.key.equals(name, ignoreCase = true) }?.value
    }

    private fun shouldBlockSiteResource(uri: Uri, request: WebResourceRequest): Boolean {
        val host = uri.host ?: return false
        if (hostMatchesAny(host, AD_HOST_SUFFIXES)) return true

        val pathLower = (uri.path ?: "").lowercase()
        val accept = findHeaderIgnoreCase(request.requestHeaders, "Accept")?.lowercase() ?: ""
        val secFetchDest = findHeaderIgnoreCase(request.requestHeaders, "Sec-Fetch-Dest")?.lowercase() ?: ""
        val isLikelyMedia = pathLower.contains(".m3u8") ||
            pathLower.contains("/range/") ||
            pathLower.endsWith(".ts") ||
            pathLower.endsWith(".m4s") ||
            pathLower.endsWith(".mp4") ||
            pathLower.endsWith(".vtt")
        val isScript = if (secFetchDest.isNotEmpty()) {
            secFetchDest == "script"
        } else {
            !isLikelyMedia && (
                pathLower.endsWith(".js") ||
                    pathLower.contains(".js?") ||
                    accept.contains("javascript")
            )
        }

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

    private fun shouldProxySubRequest(uri: Uri, request: WebResourceRequest): Boolean {
        if (request.isForMainFrame) return false
        if (!uri.scheme.equals("https", ignoreCase = true)) return false
        val host = uri.host?.lowercase() ?: return false
        if (host == "localhost" || host == "127.0.0.1") return false
        if (hostMatchesSuffix(host, "fonts.googleapis.com") ||
            hostMatchesSuffix(host, "fonts.gstatic.com") ||
            hostMatchesSuffix(host, "youtube-nocookie.com") ||
            hostMatchesSuffix(host, "youtube.com") ||
            hostMatchesAny(host, ALLOWED_SCRIPT_HOSTS)
        ) {
            return false
        }
        val pathLower = (uri.path ?: "").lowercase()
        val isStreamOrApi = pathLower.contains(".m3u8") ||
            pathLower.contains("/range/") ||
            pathLower.endsWith(".ts") ||
            pathLower.endsWith(".m4s") ||
            pathLower.endsWith(".mp4") ||
            pathLower.endsWith(".vtt") ||
            pathLower.endsWith(".key") ||
            pathLower.startsWith("/api/")
        return isStreamOrApi || !hostMatchesAny(host, ALLOWED_TOP_LEVEL_HOSTS)
    }

    private fun proxyThroughDoH(uri: Uri, request: WebResourceRequest): WebResourceResponse? {
        val method = request.method ?: "GET"
        val reqOrigin = findHeaderIgnoreCase(request.requestHeaders, "Origin")
        if (method.equals("OPTIONS", ignoreCase = true)) {
            val reqHeaders = findHeaderIgnoreCase(
                request.requestHeaders,
                "Access-Control-Request-Headers"
            ) ?: "Range, Origin, Accept, Content-Type"
            val corsHeaders = LinkedHashMap<String, String>().apply {
                put("Access-Control-Allow-Origin", reqOrigin ?: "*")
                put("Access-Control-Allow-Methods", "GET, HEAD, OPTIONS")
                put("Access-Control-Allow-Headers", reqHeaders)
                put("Access-Control-Max-Age", "86400")
                put("Vary", "Origin")
            }
            return WebResourceResponse(
                "text/plain",
                "utf-8",
                200,
                "OK",
                corsHeaders,
                ByteArrayInputStream(ByteArray(0))
            )
        }
        if (!method.equals("GET", ignoreCase = true) && !method.equals("HEAD", ignoreCase = true)) {
            return null
        }

        var resp: okhttp3.Response? = null
        return try {
            val builder = Request.Builder().url(uri.toString())
            if (method.equals("HEAD", ignoreCase = true)) {
                builder.head()
            } else {
                builder.get()
            }
            for (headerName in listOf("Accept", "Range", "Origin", "Referer", "If-Range")) {
                findHeaderIgnoreCase(request.requestHeaders, headerName)?.let { value ->
                    builder.header(headerName, value)
                }
            }
            val ua = findHeaderIgnoreCase(request.requestHeaders, "User-Agent")
                ?: defaultWebUa.takeIf { it.isNotBlank() }
            if (!ua.isNullOrBlank()) {
                builder.header("User-Agent", ua)
            }

            resp = siteHttpClient.newCall(builder.build()).execute()
            val status = resp.code
            if (status !in 100..599 || status == 204 || status == 304) {
                resp.close()
                return null
            }

            val (mime, encoding) = inferMimeAndEncoding(resp.header("Content-Type"), uri.path)
            val hadContentEncoding = !resp.header("Content-Encoding").isNullOrBlank()
            val respHeaders = LinkedHashMap<String, String>()
            var hasAcao = false
            var hasExpose = false
            for ((name, value) in resp.headers) {
                val lower = name.lowercase()
                if (lower == "transfer-encoding" ||
                    lower == "connection" ||
                    lower == "keep-alive" ||
                    lower == "content-encoding" ||
                    lower == "set-cookie" ||
                    (hadContentEncoding && lower == "content-length")
                ) {
                    continue
                }
                if (lower == "access-control-allow-origin") hasAcao = true
                if (lower == "access-control-expose-headers") hasExpose = true
                respHeaders[name] = value
            }
            if (reqOrigin != null && status in 200..299) {
                if (!hasAcao) {
                    respHeaders["Access-Control-Allow-Origin"] = reqOrigin
                }
                if (!hasExpose) {
                    respHeaders["Access-Control-Expose-Headers"] =
                        "Content-Length, Content-Range, Accept-Ranges"
                }
            }

            val reason = resp.message.ifBlank { httpReasonPhrase(status) }
            val stream = resp.body?.byteStream() ?: ByteArrayInputStream(ByteArray(0))
            WebResourceResponse(mime, encoding, status, reason, respHeaders, stream)
        } catch (_: Exception) {
            try {
                resp?.close()
            } catch (_: Exception) {
            }
            null
        }
    }

    private fun inferMimeAndEncoding(contentTypeHeader: String?, path: String?): Pair<String, String?> {
        var mime = ""
        var charset: String? = null
        if (!contentTypeHeader.isNullOrBlank()) {
            val parts = contentTypeHeader.split(';')
            mime = parts.firstOrNull()?.trim()?.lowercase() ?: ""
            for (part in parts.drop(1)) {
                val trimmed = part.trim()
                if (trimmed.startsWith("charset=", ignoreCase = true)) {
                    charset = trimmed.substringAfter('=').trim().trim('"').ifEmpty { null }
                }
            }
        }
        val pathLower = (path ?: "").lowercase()
        if (mime.isEmpty() || mime == "application/octet-stream") {
            mime = when {
                pathLower.contains(".m3u8") -> "application/vnd.apple.mpegurl"
                pathLower.endsWith(".vtt") -> "text/vtt"
                pathLower.endsWith(".ts") -> "video/mp2t"
                pathLower.endsWith(".m4s") || pathLower.endsWith(".mp4") -> "video/mp4"
                pathLower.endsWith(".jpg") || pathLower.endsWith(".jpeg") -> "image/jpeg"
                pathLower.endsWith(".png") -> "image/png"
                pathLower.endsWith(".webp") -> "image/webp"
                pathLower.endsWith(".json") -> "application/json"
                else -> mime.ifEmpty { "application/octet-stream" }
            }
        }
        val isBinary = mime.startsWith("video/") ||
            mime.startsWith("audio/") ||
            mime.startsWith("image/") ||
            mime == "application/octet-stream"
        val encoding = if (isBinary) null else (charset ?: "utf-8")
        return Pair(mime, encoding)
    }

    private fun httpReasonPhrase(code: Int): String = when (code) {
        200 -> "OK"
        206 -> "Partial Content"
        301 -> "Moved Permanently"
        302 -> "Found"
        307 -> "Temporary Redirect"
        308 -> "Permanent Redirect"
        400 -> "Bad Request"
        401 -> "Unauthorized"
        403 -> "Forbidden"
        404 -> "Not Found"
        416 -> "Range Not Satisfiable"
        429 -> "Too Many Requests"
        500 -> "Internal Server Error"
        502 -> "Bad Gateway"
        503 -> "Service Unavailable"
        else -> "HTTP $code"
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
