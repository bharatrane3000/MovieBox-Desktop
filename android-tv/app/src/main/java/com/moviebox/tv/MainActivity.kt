package com.moviebox.tv

import android.annotation.SuppressLint
import android.content.Intent
import android.graphics.Color
import android.net.Uri
import android.os.Bundle
import android.view.Gravity
import android.view.KeyEvent
import android.view.View
import android.webkit.JavascriptInterface
import android.webkit.RenderProcessGoneDetail
import android.webkit.WebChromeClient
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.TextView
import android.widget.Toast
import androidx.activity.OnBackPressedCallback
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import org.json.JSONArray
import org.json.JSONObject
import java.util.concurrent.Executors

class MainActivity : AppCompatActivity() {

    private lateinit var webView: WebView
    private lateinit var splashContainer: LinearLayout
    private lateinit var splashStatus: TextView
    private val bgExecutor = Executors.newSingleThreadExecutor()
    private var serverUrl: String? = null
    private var lastBackPressMs = 0L

    private val playerLauncher = registerForActivityResult(
        ActivityResultContracts.StartActivityForResult()
    ) {
        if (::webView.isInitialized) {
            webView.post {
                webView.evaluateJavascript("window.movieboxOnPlayerClosed && window.movieboxOnPlayerClosed();", null)
            }
        }
    }

    @SuppressLint("SetJavaScriptEnabled")
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        val isTvDevice = NativeServer.detectIsTv(applicationContext)
        WindowCompat.setDecorFitsSystemWindows(window, true)
        WindowInsetsControllerCompat(window, window.decorView).apply {
            isAppearanceLightStatusBars = false
            isAppearanceLightNavigationBars = false
        }

        val root = FrameLayout(this).apply {
            setBackgroundColor(Color.parseColor("#090C12"))
        }
        ViewCompat.setOnApplyWindowInsetsListener(root) { v, insets ->
            val bars = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout())
            v.setPadding(bars.left, bars.top, bars.right, bars.bottom)
            insets
        }

        webView = WebView(this).apply {
            setBackgroundColor(Color.parseColor("#090C12"))
            visibility = View.INVISIBLE
            isFocusable = true
            isFocusableInTouchMode = true
            setLayerType(View.LAYER_TYPE_HARDWARE, null)
            settings.apply {
                javaScriptEnabled = true
                domStorageEnabled = true
                useWideViewPort = true
                loadWithOverviewMode = true
                mediaPlaybackRequiresUserGesture = false
                mixedContentMode = WebSettings.MIXED_CONTENT_COMPATIBILITY_MODE
                allowFileAccess = false
                setSupportZoom(false)
            }
            addJavascriptInterface(AndroidBridge(), "MovieBoxAndroid")
            webChromeClient = WebChromeClient()
            webViewClient = object : WebViewClient() {
                override fun onPageFinished(view: WebView?, url: String?) {
                    super.onPageFinished(view, url)
                    splashContainer.visibility = View.GONE
                    webView.visibility = View.VISIBLE
                    webView.requestFocus()
                }

                @SuppressLint("NewApi")
                override fun onRenderProcessGone(view: WebView?, detail: RenderProcessGoneDetail?): Boolean {
                    serverUrl?.let { url ->
                        view?.post { view.loadUrl(if (isTvDevice) "$url/?tv=1" else url) }
                    }
                    return true
                }
            }
        }

        splashContainer = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER
            setBackgroundColor(Color.parseColor("#090C12"))
            setPadding(48, 48, 48, 48)
        }

        val titleView = TextView(this).apply {
            text = if (isTvDevice) "MultiCinema TV" else "MultiCinema"
            textSize = 28f
            setTextColor(Color.WHITE)
            gravity = Gravity.CENTER
        }
        val spinner = ProgressBar(this).apply {
            isIndeterminate = true
            setPadding(0, 32, 0, 24)
        }
        splashStatus = TextView(this).apply {
            text = "Starting MultiCinema..."
            textSize = 15f
            setTextColor(Color.parseColor("#98A2B3"))
            gravity = Gravity.CENTER
        }

        splashContainer.addView(titleView)
        splashContainer.addView(spinner)
        splashContainer.addView(splashStatus)

        root.addView(
            webView,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT
            )
        )
        root.addView(
            splashContainer,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT
            )
        )
        setContentView(root)

        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {
                if (::webView.isInitialized && webView.visibility == View.VISIBLE) {
                    webView.evaluateJavascript("Boolean(window.movieboxHandleBack && window.movieboxHandleBack())") { result ->
                        if (result == "true") {
                            return@evaluateJavascript
                        }
                        confirmExitOrFinish()
                    }
                } else {
                    confirmExitOrFinish()
                }
            }
        })

        startBackendAndLoadUi()
    }

    private fun confirmExitOrFinish() {
        val now = System.currentTimeMillis()
        if (now - lastBackPressMs < 2000L) {
            finish()
        } else {
            lastBackPressMs = now
            Toast.makeText(this, "Press Back again to exit MultiCinema", Toast.LENGTH_SHORT).show()
        }
    }

    private fun startBackendAndLoadUi() {
        bgExecutor.execute {
            try {
                val url = NativeServer.ensureStarted(applicationContext)
                serverUrl = url
                val isTv = NativeServer.detectIsTv(applicationContext)
                val targetUrl = if (isTv) "$url/?tv=1" else url
                runOnUiThread {
                    if (!isFinishing && !isDestroyed) {
                        webView.loadUrl(targetUrl)
                    }
                }
            } catch (ex: Throwable) {
                runOnUiThread {
                    val msg = ex.message ?: ex.javaClass.simpleName
                    splashStatus.text = "Startup failed: $msg"
                    Toast.makeText(this, "MultiCinema startup error: $msg", Toast.LENGTH_LONG).show()
                }
            }
        }
    }

    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        if (event.keyCode == KeyEvent.KEYCODE_DPAD_CENTER && ::webView.isInitialized && webView.visibility == View.VISIBLE) {
            // Let WebView trigger both JS keydown/click listeners and native inputs/selects cleanly.
            if (super.dispatchKeyEvent(event)) {
                return true
            }
        }
        return super.dispatchKeyEvent(event)
    }

    override fun onDestroy() {
        bgExecutor.shutdownNow()
        super.onDestroy()
    }

    private inner class AndroidBridge {
        @JavascriptInterface
        fun isTv(): Boolean = NativeServer.detectIsTv(applicationContext)

        @JavascriptInterface
        fun playVideo(payloadJson: String) {
            runOnUiThread {
                try {
                    val obj = JSONObject(payloadJson)
                    val mode = obj.optString("playback_mode", "android_tv")
                    val streamUrl = obj.optString("stream_url", "")
                    if (streamUrl.isBlank()) {
                        Toast.makeText(this@MainActivity, "Missing stream URL", Toast.LENGTH_SHORT).show()
                        return@runOnUiThread
                    }
                    val title = obj.optString("title", "MultiCinema")
                    val subtitleUrl = obj.optString("subtitle_url", "")
                    val headersArr = obj.optJSONArray("headers") ?: JSONArray()

                    if (mode == "android_external" && !streamUrl.startsWith("file://", ignoreCase = true)) {
                        launchExternalPlayer(streamUrl, title, subtitleUrl, headersArr)
                        return@runOnUiThread
                    }

                    val intent = Intent(this@MainActivity, PlayerActivity::class.java).apply {
                        putExtra(PlayerActivity.EXTRA_STREAM_URL, streamUrl)
                        putExtra(PlayerActivity.EXTRA_TITLE, title)
                        putExtra(PlayerActivity.EXTRA_SUBTITLE_URL, subtitleUrl)
                        putExtra(PlayerActivity.EXTRA_HEADERS_JSON, headersArr.toString())
                        putExtra(PlayerActivity.EXTRA_RESUME_SECONDS, obj.optLong("resumed_from_seconds", 0L))
                        putExtra(PlayerActivity.EXTRA_HISTORY_JSON, obj.optJSONObject("history")?.toString() ?: "")
                        putExtra(PlayerActivity.EXTRA_SERVER_URL, serverUrl ?: "")
                    }
                    playerLauncher.launch(intent)
                } catch (ex: Exception) {
                    Toast.makeText(this@MainActivity, "Player launch failed: ${ex.message}", Toast.LENGTH_LONG).show()
                }
            }
        }

        @JavascriptInterface
        fun openSite(url: String, label: String) {
            runOnUiThread {
                val uri = Uri.parse(url)
                if (!WebSiteActivity.isAllowedTopLevelUri(uri)) {
                    Toast.makeText(this@MainActivity, "Unsupported external URL", Toast.LENGTH_SHORT).show()
                    return@runOnUiThread
                }
                val intent = Intent(this@MainActivity, WebSiteActivity::class.java).apply {
                    putExtra(WebSiteActivity.EXTRA_URL, url)
                    putExtra(WebSiteActivity.EXTRA_TITLE, label)
                }
                startActivity(intent)
            }
        }
    }

    private fun launchExternalPlayer(
        streamUrl: String,
        title: String,
        subtitleUrl: String,
        headersArr: JSONArray,
    ) {
        val intent = Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(Uri.parse(streamUrl), "video/*")
            putExtra("title", title)
            if (subtitleUrl.isNotBlank()) {
                val subUri = Uri.parse(subtitleUrl)
                putExtra("subtitles_location", subUri)
                putExtra("subs", arrayOf(subUri))
            }
            if (headersArr.length() > 0) {
                val flat = ArrayList<String>()
                for (i in 0 until headersArr.length()) {
                    val pair = headersArr.optJSONArray(i) ?: continue
                    if (pair.length() >= 2) {
                        flat.add(pair.optString(0))
                        flat.add(pair.optString(1))
                    }
                }
                if (flat.isNotEmpty()) {
                    putExtra("headers", flat.toTypedArray())
                }
            }
        }
        try {
            startActivity(Intent.createChooser(intent, "Play with External Player"))
        } catch (_: Exception) {
            Toast.makeText(this, "No external video player (VLC/MX) found; using built-in player.", Toast.LENGTH_SHORT).show()
            val fallback = Intent(this, PlayerActivity::class.java).apply {
                putExtra(PlayerActivity.EXTRA_STREAM_URL, streamUrl)
                putExtra(PlayerActivity.EXTRA_TITLE, title)
                putExtra(PlayerActivity.EXTRA_SUBTITLE_URL, subtitleUrl)
                putExtra(PlayerActivity.EXTRA_HEADERS_JSON, headersArr.toString())
                putExtra(PlayerActivity.EXTRA_SERVER_URL, serverUrl ?: "")
            }
            playerLauncher.launch(fallback)
        }
    }
}
