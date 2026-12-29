package com.moviebox.tv

import android.annotation.SuppressLint
import android.app.AlertDialog
import android.content.Intent
import android.content.pm.ActivityInfo
import android.graphics.Color
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.view.GestureDetector
import android.view.Gravity
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.view.WindowManager
import android.widget.Button
import android.widget.FrameLayout
import android.widget.HorizontalScrollView
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.SeekBar
import android.widget.TextView
import android.widget.Toast
import androidx.annotation.OptIn
import androidx.appcompat.app.AppCompatActivity
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MimeTypes
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.TrackSelectionOverride
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DefaultDataSource
import androidx.media3.datasource.okhttp.OkHttpDataSource
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.ui.AspectRatioFrameLayout
import androidx.media3.ui.PlayerView
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONArray
import org.json.JSONObject
import java.util.concurrent.TimeUnit

@OptIn(UnstableApi::class)
class PlayerActivity : AppCompatActivity() {

    companion object {
        const val EXTRA_STREAM_URL = "stream_url"
        const val EXTRA_TITLE = "title"
        const val EXTRA_SUBTITLE_URL = "subtitle_url"
        const val EXTRA_HEADERS_JSON = "headers_json"
        const val EXTRA_RESUME_SECONDS = "resume_seconds"
        const val EXTRA_HISTORY_JSON = "history_json"
        const val EXTRA_SERVER_URL = "server_url"
    }

    private var player: ExoPlayer? = null
    private lateinit var playerView: PlayerView
    private lateinit var osdRoot: LinearLayout
    private lateinit var loadingSpinner: ProgressBar
    private lateinit var seekFlashLabel: TextView
    private lateinit var titleLabel: TextView
    private lateinit var timeLabel: TextView
    private lateinit var seekBar: SeekBar
    private lateinit var btnPlayPause: Button
    private lateinit var btnAudio: Button
    private lateinit var btnSubtitles: Button
    private lateinit var btnResize: Button
    private lateinit var btnExternal: Button
    private lateinit var btnClose: Button

    private val handler = Handler(Looper.getMainLooper())
    private val httpClient = OkHttpClient.Builder()
        .dns(MultiCinemaDns)
        .connectTimeout(15, TimeUnit.SECONDS)
        .readTimeout(30, TimeUnit.SECONDS)
        .followRedirects(true)
        .followSslRedirects(true)
        .build()

    private var streamUrl: String = ""
    private var titleText: String = "MultiCinema"
    private var subtitleUrl: String = ""
    private var headersMap: MutableMap<String, String> = LinkedHashMap()
    private var resumeSeconds: Long = 0L
    private var historyJson: String = ""
    private var serverUrl: String = ""

    private var osdVisible = true
    private var subtitlesEnabled = true
    private var resizeModeIdx = 0
    private var portraitMode = false
    private var tickCount = 0
    private var appliedInitialSeek = false

    private val resizeModes = listOf(
        AspectRatioFrameLayout.RESIZE_MODE_FIT to "Fit",
        AspectRatioFrameLayout.RESIZE_MODE_ZOOM to "Zoom",
        AspectRatioFrameLayout.RESIZE_MODE_FILL to "Stretch",
    )

    private val hideOsdRunnable = Runnable { setOsdVisible(false) }
    private val hideFlashRunnable = Runnable { seekFlashLabel.visibility = View.GONE }

    private val tickerRunnable = object : Runnable {
        override fun run() {
            updateProgressUi()
            tickCount++
            if (tickCount % 15 == 0) {
                reportProgress(finalSave = false)
            }
            handler.postDelayed(this, 1000L)
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        hideSystemBars()

        streamUrl = intent.getStringExtra(EXTRA_STREAM_URL).orEmpty()
        titleText = intent.getStringExtra(EXTRA_TITLE).orEmpty().ifBlank { "MultiCinema" }
        subtitleUrl = intent.getStringExtra(EXTRA_SUBTITLE_URL).orEmpty()
        resumeSeconds = intent.getLongExtra(EXTRA_RESUME_SECONDS, 0L).coerceAtLeast(0L)
        historyJson = intent.getStringExtra(EXTRA_HISTORY_JSON).orEmpty()
        serverUrl = intent.getStringExtra(EXTRA_SERVER_URL).orEmpty()

        parseHeaders(intent.getStringExtra(EXTRA_HEADERS_JSON).orEmpty())

        buildUi()
        initPlayer()
        showOsdTemporarily()
        handler.postDelayed(tickerRunnable, 1000L)
    }

    private fun hideSystemBars() {
        WindowCompat.setDecorFitsSystemWindows(window, false)
        val controller = WindowInsetsControllerCompat(window, window.decorView)
        controller.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        controller.hide(WindowInsetsCompat.Type.systemBars())
    }

    private fun parseHeaders(raw: String) {
        if (raw.isBlank()) return
        try {
            val arr = JSONArray(raw)
            for (i in 0 until arr.length()) {
                val pair = arr.optJSONArray(i) ?: continue
                if (pair.length() >= 2) {
                    val k = pair.optString(0)
                    val v = pair.optString(1)
                    if (k.isNotBlank()) headersMap[k] = v
                }
            }
        } catch (_: Exception) {
        }
    }

    @SuppressLint("ClickableViewAccessibility")
    private fun buildUi() {
        val root = FrameLayout(this).apply {
            setBackgroundColor(Color.BLACK)
        }

        val gestureDetector = GestureDetector(
            this,
            object : GestureDetector.SimpleOnGestureListener() {
                override fun onDown(e: MotionEvent): Boolean = true

                override fun onSingleTapConfirmed(e: MotionEvent): Boolean {
                    if (osdVisible) {
                        setOsdVisible(false)
                    } else {
                        showOsdTemporarily()
                    }
                    return true
                }

                override fun onDoubleTap(e: MotionEvent): Boolean {
                    val w = playerView.width.coerceAtLeast(1)
                    when {
                        e.x < w * 0.42f -> seekRelative(-10_000L)
                        e.x > w * 0.58f -> seekRelative(10_000L)
                        else -> togglePlayPause()
                    }
                    return true
                }
            }
        )

        playerView = PlayerView(this).apply {
            useController = false
            resizeMode = AspectRatioFrameLayout.RESIZE_MODE_FIT
            setBackgroundColor(Color.BLACK)
            setOnTouchListener { _, ev ->
                gestureDetector.onTouchEvent(ev)
                true
            }
        }
        root.addView(
            playerView,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT
            )
        )

        loadingSpinner = ProgressBar(this).apply {
            isIndeterminate = true
            visibility = View.VISIBLE
        }
        root.addView(
            loadingSpinner,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.WRAP_CONTENT,
                FrameLayout.LayoutParams.WRAP_CONTENT,
                Gravity.CENTER
            )
        )

        seekFlashLabel = TextView(this).apply {
            textSize = 20f
            setTextColor(Color.WHITE)
            setBackgroundColor(Color.argb(185, 9, 12, 18))
            setPadding(36, 18, 36, 18)
            visibility = View.GONE
        }
        root.addView(
            seekFlashLabel,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.WRAP_CONTENT,
                FrameLayout.LayoutParams.WRAP_CONTENT,
                Gravity.CENTER_HORIZONTAL or Gravity.TOP
            ).apply { topMargin = 80 }
        )

        osdRoot = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(Color.argb(210, 9, 12, 18))
            setPadding(42, 24, 42, 32)
        }

        titleLabel = TextView(this).apply {
            text = titleText
            textSize = 19f
            setTextColor(Color.WHITE)
            setPadding(0, 0, 0, 12)
        }
        osdRoot.addView(titleLabel)

        val seekRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        seekBar = SeekBar(this).apply {
            max = 1000
            isFocusable = false
            setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
                override fun onProgressChanged(sb: SeekBar?, progress: Int, fromUser: Boolean) {
                    if (fromUser) {
                        val dur = player?.duration ?: 0L
                        if (dur > 0) {
                            player?.seekTo((dur * progress) / 1000L)
                        }
                    }
                }
                override fun onStartTrackingTouch(sb: SeekBar?) {}
                override fun onStopTrackingTouch(sb: SeekBar?) {}
            })
        }
        timeLabel = TextView(this).apply {
            text = "00:00 / 00:00"
            textSize = 13f
            setTextColor(Color.parseColor("#D0D7E2"))
            setPadding(18, 0, 0, 0)
        }
        seekRow.addView(seekBar, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        seekRow.addView(timeLabel)
        osdRoot.addView(seekRow)

        val btnBar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.START or Gravity.CENTER_VERTICAL
            setPadding(0, 18, 0, 0)
        }

        fun makeBtn(label: String, onClick: () -> Unit): Button {
            return Button(this).apply {
                text = label
                textSize = 13f
                setTextColor(Color.WHITE)
                isAllCaps = false
                setBackgroundResource(R.drawable.focus_pill_bg)
                setPadding(24, 10, 24, 10)
                isFocusable = true
                setOnClickListener {
                    showOsdTemporarily()
                    onClick()
                }
            }
        }

        btnPlayPause = makeBtn("⏸ Pause") { togglePlayPause() }
        val btnRew = makeBtn("↺ -10s") { seekRelative(-10_000L) }
        val btnFwd = makeBtn("↻ +10s") { seekRelative(10_000L) }
        btnAudio = makeBtn("🔊 Audio") { pickAudioTrack() }
        btnSubtitles = makeBtn("💬 Subtitles") { pickSubtitleTrack() }
        btnResize = makeBtn("⛶ Fit") { cycleResizeMode() }
        val btnRotate = makeBtn("⟳ Rotate") { toggleRotation() }
        btnExternal = makeBtn("External") { openInExternalApp() }
        btnClose = makeBtn("✕ Back") { finish() }

        val buttons = listOf(btnPlayPause, btnRew, btnFwd, btnAudio, btnSubtitles, btnResize, btnRotate, btnExternal, btnClose)
        buttons.forEachIndexed { idx, b ->
            val lp = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
            ).apply {
                if (idx > 0) marginStart = 12
            }
            btnBar.addView(b, lp)
        }

        val btnScroll = HorizontalScrollView(this).apply {
            isHorizontalScrollBarEnabled = false
            addView(
                btnBar,
                FrameLayout.LayoutParams(
                    FrameLayout.LayoutParams.WRAP_CONTENT,
                    FrameLayout.LayoutParams.WRAP_CONTENT
                )
            )
        }

        osdRoot.addView(btnScroll)
        ViewCompat.setOnApplyWindowInsetsListener(osdRoot) { v, insets ->
            val bars = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout())
            v.setPadding(42 + bars.left, 24, 42 + bars.right, 28 + bars.bottom)
            insets
        }
        root.addView(
            osdRoot,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.WRAP_CONTENT,
                Gravity.BOTTOM
            )
        )
        setContentView(root)
    }

    private fun initPlayer() {
        val httpFactory = OkHttpDataSource.Factory(httpClient)
        if (headersMap.isNotEmpty()) {
            httpFactory.setDefaultRequestProperties(headersMap)
        }
        headersMap.entries.firstOrNull { it.key.equals("user-agent", ignoreCase = true) }?.let {
            httpFactory.setUserAgent(it.value)
        }

        val dataSourceFactory = DefaultDataSource.Factory(this, httpFactory)
        val exo = ExoPlayer.Builder(this)
            .setMediaSourceFactory(DefaultMediaSourceFactory(dataSourceFactory))
            .build()

        val mediaBuilder = MediaItem.Builder().setUri(Uri.parse(streamUrl))
        if (subtitleUrl.isNotBlank()) {
            val mime = if (subtitleUrl.lowercase().contains(".vtt")) {
                MimeTypes.TEXT_VTT
            } else {
                MimeTypes.APPLICATION_SUBRIP
            }
            val subCfg = MediaItem.SubtitleConfiguration.Builder(Uri.parse(subtitleUrl))
                .setMimeType(mime)
                .setLanguage("en")
                .setSelectionFlags(C.SELECTION_FLAG_DEFAULT)
                .build()
            mediaBuilder.setSubtitleConfigurations(listOf(subCfg))
        }

        exo.addListener(object : Player.Listener {
            override fun onPlaybackStateChanged(playbackState: Int) {
                loadingSpinner.visibility =
                    if (playbackState == Player.STATE_BUFFERING) View.VISIBLE else View.GONE
                if (playbackState == Player.STATE_READY && !appliedInitialSeek && resumeSeconds > 0L) {
                    appliedInitialSeek = true
                    exo.seekTo(resumeSeconds * 1000L)
                }
                if (playbackState == Player.STATE_ENDED) {
                    reportProgress(finalSave = true, forceCompleted = true)
                }
                updatePlayButtonLabel()
            }

            override fun onIsPlayingChanged(isPlaying: Boolean) {
                updatePlayButtonLabel()
            }

            override fun onPlayerError(error: PlaybackException) {
                loadingSpinner.visibility = View.GONE
                showPlayerError(error.message ?: "Stream playback failed")
            }
        })

        player = exo
        playerView.player = exo
        exo.setMediaItem(mediaBuilder.build())
        exo.prepare()
        exo.playWhenReady = true
    }

    private fun updatePlayButtonLabel() {
        val playing = player?.isPlaying == true
        btnPlayPause.text = if (playing) "⏸ Pause" else "▶ Play"
    }

    private fun togglePlayPause() {
        val p = player ?: return
        if (p.isPlaying) {
            p.pause()
            flashOverlay("⏸ Paused")
        } else {
            p.play()
            flashOverlay("▶ Playing")
        }
        updatePlayButtonLabel()
    }

    private fun seekRelative(deltaMs: Long) {
        val p = player ?: return
        val dur = p.duration
        val target = (p.currentPosition + deltaMs).coerceAtLeast(0L)
        val clamped = if (dur > 0) target.coerceAtMost(dur) else target
        p.seekTo(clamped)
        flashOverlay(if (deltaMs < 0) "↺ -10s" else "↻ +10s")
        updateProgressUi()
    }

    private fun flashOverlay(msg: String) {
        seekFlashLabel.text = msg
        seekFlashLabel.visibility = View.VISIBLE
        handler.removeCallbacks(hideFlashRunnable)
        handler.postDelayed(hideFlashRunnable, 1300L)
    }

    private fun setOsdVisible(show: Boolean) {
        osdVisible = show
        osdRoot.visibility = if (show) View.VISIBLE else View.GONE
        if (show) {
            btnPlayPause.requestFocus()
        }
    }

    private fun showOsdTemporarily() {
        setOsdVisible(true)
        handler.removeCallbacks(hideOsdRunnable)
        handler.postDelayed(hideOsdRunnable, 5000L)
    }

    private fun updateProgressUi() {
        val p = player ?: return
        val pos = p.currentPosition.coerceAtLeast(0L)
        val dur = p.duration
        if (dur > 0L) {
            seekBar.progress = ((pos * 1000L) / dur).toInt().coerceIn(0, 1000)
            timeLabel.text = "${formatMs(pos)} / ${formatMs(dur)}"
        } else {
            seekBar.progress = 0
            timeLabel.text = "${formatMs(pos)} / LIVE"
        }
    }

    private fun formatMs(ms: Long): String {
        val total = (ms / 1000L).coerceAtLeast(0L)
        val h = total / 3600L
        val m = (total % 3600L) / 60L
        val s = total % 60L
        return if (h > 0) String.format("%d:%02d:%02d", h, m, s) else String.format("%02d:%02d", m, s)
    }

    private fun pickAudioTrack() {
        val p = player ?: return
        val options = mutableListOf<Pair<String, Pair<androidx.media3.common.TrackGroup, Int>>>()
        for (group in p.currentTracks.groups) {
            if (group.type != C.TRACK_TYPE_AUDIO) continue
            for (i in 0 until group.length) {
                val fmt = group.getTrackFormat(i)
                val lang = fmt.language ?: "und"
                val label = fmt.label ?: lang.uppercase()
                val channels = if (fmt.channelCount > 0) "${fmt.channelCount}ch" else ""
                val text = listOf(label, lang, channels).filter { it.isNotBlank() }.distinct().joinToString(" · ")
                val mark = if (group.isTrackSelected(i)) "✓ " else ""
                options.add("${mark}Track ${options.size + 1}: $text" to (group.mediaTrackGroup to i))
            }
        }
        if (options.isEmpty()) {
            Toast.makeText(this, "Single audio track", Toast.LENGTH_SHORT).show()
            return
        }
        AlertDialog.Builder(this)
            .setTitle("Select Audio Track")
            .setItems(options.map { it.first }.toTypedArray()) { _, which ->
                val (trackGroup, trackIdx) = options[which].second
                p.trackSelectionParameters = p.trackSelectionParameters
                    .buildUpon()
                    .setOverrideForType(TrackSelectionOverride(trackGroup, trackIdx))
                    .build()
                showOsdTemporarily()
            }
            .show()
    }

    private fun pickSubtitleTrack() {
        val p = player ?: return
        val items = mutableListOf("Off")
        val tracks = mutableListOf<Pair<androidx.media3.common.TrackGroup, Int>?>()
        tracks.add(null)

        for (group in p.currentTracks.groups) {
            if (group.type != C.TRACK_TYPE_TEXT) continue
            for (i in 0 until group.length) {
                val fmt = group.getTrackFormat(i)
                val title = fmt.label ?: fmt.language ?: "Subtitle ${items.size}"
                val mark = if (group.isTrackSelected(i)) "✓ " else ""
                items.add("$mark$title")
                tracks.add(group.mediaTrackGroup to i)
            }
        }

        if (tracks.size == 1) {
            Toast.makeText(this, "No subtitles available", Toast.LENGTH_SHORT).show()
            return
        }

        AlertDialog.Builder(this)
            .setTitle("Subtitles")
            .setItems(items.toTypedArray()) { _, which ->
                val selected = tracks[which]
                val builder = p.trackSelectionParameters.buildUpon()
                if (selected == null) {
                    subtitlesEnabled = false
                    builder.setTrackTypeDisabled(C.TRACK_TYPE_TEXT, true)
                } else {
                    subtitlesEnabled = true
                    builder.setTrackTypeDisabled(C.TRACK_TYPE_TEXT, false)
                    builder.setOverrideForType(TrackSelectionOverride(selected.first, selected.second))
                }
                p.trackSelectionParameters = builder.build()
                showOsdTemporarily()
            }
            .show()
    }

    private fun cycleResizeMode() {
        resizeModeIdx = (resizeModeIdx + 1) % resizeModes.size
        val (mode, label) = resizeModes[resizeModeIdx]
        playerView.resizeMode = mode
        btnResize.text = "⛶ $label"
        flashOverlay("Aspect: $label")
    }

    private fun toggleRotation() {
        portraitMode = !portraitMode
        requestedOrientation = if (portraitMode) {
            ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT
        } else {
            ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
        }
        showOsdTemporarily()
    }

    private fun openInExternalApp() {
        if (streamUrl.startsWith("file://", ignoreCase = true)) {
            Toast.makeText(this, "Offline downloads use built-in MultiCinema Player.", Toast.LENGTH_SHORT).show()
            return
        }
        val intent = Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(Uri.parse(streamUrl), "video/*")
            putExtra("title", titleText)
            if (subtitleUrl.isNotBlank()) {
                val sub = Uri.parse(subtitleUrl)
                putExtra("subtitles_location", sub)
                putExtra("subs", arrayOf(sub))
            }
        }
        try {
            player?.pause()
            startActivity(Intent.createChooser(intent, "Open Stream in External Player"))
        } catch (_: Exception) {
            Toast.makeText(this, "No external player app installed", Toast.LENGTH_SHORT).show()
        }
    }

    private fun showPlayerError(msg: String) {
        if (isFinishing || isDestroyed) return
        AlertDialog.Builder(this)
            .setTitle("Playback Error")
            .setMessage("$msg\n\nWould you like to open this stream in an external TV player (VLC / MX Player)?")
            .setPositiveButton("Open External") { _, _ -> openInExternalApp() }
            .setNegativeButton("Close") { _, _ -> finish() }
            .show()
    }

    private fun reportProgress(finalSave: Boolean, forceCompleted: Boolean = false) {
        if (serverUrl.isBlank() || historyJson.isBlank()) return
        val p = player ?: return
        val posSecs = (p.currentPosition / 1000L).coerceAtLeast(0L)
        if (!forceCompleted && posSecs < 5L) return
        val durSecs = (p.duration / 1000L).takeIf { it > 0L }

        try {
            val base = JSONObject(historyJson)
            val payload = JSONObject().apply {
                put("provider", base.optString("provider"))
                put("subject_id", base.optString("subject_id"))
                put("title", base.optString("title"))
                if (!base.isNull("cover_url")) put("cover_url", base.optString("cover_url"))
                put("release_year", base.optString("release_year"))
                put("is_series", base.optBoolean("is_series", false))
                put("season", base.optInt("season", 0))
                put("episode", base.optInt("episode", 0))
                put("progress_seconds", posSecs)
                if (durSecs != null) put("duration_seconds", durSecs)
                else if (!base.isNull("duration_seconds")) put("duration_seconds", base.optLong("duration_seconds"))
                if (forceCompleted) put("completed", true)
                if (!base.isNull("stream_filename")) put("stream_filename", base.optString("stream_filename"))
            }
            val body = payload.toString().toRequestBody("application/json; charset=utf-8".toMediaType())
            val req = Request.Builder().url("$serverUrl/api/history/progress").post(body).build()
            Thread {
                try {
                    httpClient.newCall(req).execute().close()
                } catch (_: Exception) {
                }
            }.start()
        } catch (_: Exception) {
        }
    }

    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        if (event.action == KeyEvent.ACTION_DOWN) {
            when (event.keyCode) {
                KeyEvent.KEYCODE_BACK -> {
                    if (osdVisible) {
                        setOsdVisible(false)
                        return true
                    }
                    finish()
                    return true
                }
                KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE -> {
                    togglePlayPause()
                    showOsdTemporarily()
                    return true
                }
                KeyEvent.KEYCODE_MEDIA_REWIND -> {
                    seekRelative(-10_000L)
                    showOsdTemporarily()
                    return true
                }
                KeyEvent.KEYCODE_MEDIA_FAST_FORWARD -> {
                    seekRelative(10_000L)
                    showOsdTemporarily()
                    return true
                }
            }

            if (!osdVisible) {
                when (event.keyCode) {
                    KeyEvent.KEYCODE_DPAD_CENTER, KeyEvent.KEYCODE_ENTER -> {
                        togglePlayPause()
                        showOsdTemporarily()
                        return true
                    }
                    KeyEvent.KEYCODE_DPAD_LEFT -> {
                        seekRelative(-10_000L)
                        return true
                    }
                    KeyEvent.KEYCODE_DPAD_RIGHT -> {
                        seekRelative(10_000L)
                        return true
                    }
                    KeyEvent.KEYCODE_DPAD_UP, KeyEvent.KEYCODE_DPAD_DOWN, KeyEvent.KEYCODE_MENU -> {
                        showOsdTemporarily()
                        return true
                    }
                }
            } else {
                showOsdTemporarily()
            }
        }
        return super.dispatchKeyEvent(event)
    }

    override fun onPause() {
        reportProgress(finalSave = true)
        player?.pause()
        super.onPause()
    }

    override fun onDestroy() {
        handler.removeCallbacksAndMessages(null)
        reportProgress(finalSave = true)
        player?.release()
        player = null
        super.onDestroy()
    }
}
