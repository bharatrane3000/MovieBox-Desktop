package com.moviebox.tv

import android.app.UiModeManager
import android.content.Context
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.os.Build
import android.os.Environment
import java.io.File

object NativeServer {
    @Volatile
    private var libraryLoaded = false

    @Volatile
    var serverBaseUrl: String? = null
        private set

    private fun ensureLibraryLoaded() {
        if (libraryLoaded) return
        synchronized(this) {
            if (!libraryLoaded) {
                System.loadLibrary("moviebox_android")
                libraryLoaded = true
            }
        }
    }

    external fun startServer(
        uiDir: String,
        configDir: String,
        dataDir: String,
        cacheDir: String,
        downloadDir: String,
        isTv: Boolean,
    ): String

    fun ensureStarted(context: Context): String {
        serverBaseUrl?.let { return it }
        synchronized(this) {
            serverBaseUrl?.let { return it }
            ensureLibraryLoaded()
            val uiDir = syncUiAssets(context)
            val cfgDir = File(context.filesDir, "config").apply { mkdirs() }
            val dataDir = File(context.filesDir, "data").apply { mkdirs() }
            val cacheDir = File(context.cacheDir, "moviebox").apply { mkdirs() }
            val dlDir = resolveDownloadDir(context).apply { mkdirs() }
            val isTv = detectIsTv(context)

            val res = startServer(
                uiDir.absolutePath,
                cfgDir.absolutePath,
                dataDir.absolutePath,
                cacheDir.absolutePath,
                dlDir.absolutePath,
                isTv,
            )
            if (res.startsWith("ERR:")) {
                throw IllegalStateException(res.removePrefix("ERR:"))
            }
            if (res.isBlank()) {
                throw IllegalStateException("MultiCinema engine returned an empty URL.")
            }
            serverBaseUrl = res
            return res
        }
    }

    fun detectIsTv(context: Context): Boolean {
        if (BuildConfig.FORCE_TV_MODE) {
            return true
        }
        val uiModeManager = context.getSystemService(Context.UI_MODE_SERVICE) as? UiModeManager
        if (uiModeManager?.currentModeType == Configuration.UI_MODE_TYPE_TELEVISION) {
            return true
        }
        val pm = context.packageManager
        if (pm.hasSystemFeature(PackageManager.FEATURE_LEANBACK)) {
            return true
        }
        @Suppress("DEPRECATION")
        if (pm.hasSystemFeature(PackageManager.FEATURE_TELEVISION)) {
            return true
        }
        return !pm.hasSystemFeature(PackageManager.FEATURE_TOUCHSCREEN)
    }

    private fun resolveDownloadDir(context: Context): File {
        return context.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS)
            ?: File(context.filesDir, "downloads")
    }

    private fun syncUiAssets(context: Context): File {
        val targetDir = File(context.filesDir, "ui").apply { mkdirs() }
        val pkgInfo = context.packageManager.getPackageInfo(context.packageName, 0)
        val versionCode = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            pkgInfo.longVersionCode
        } else {
            @Suppress("DEPRECATION")
            pkgInfo.versionCode.toLong()
        }
        val stamp = "${versionCode}_${pkgInfo.lastUpdateTime}"
        val stampFile = File(targetDir, ".asset_stamp")
        if (stampFile.exists() && stampFile.readText().trim() == stamp && File(targetDir, "index.html").exists()) {
            return targetDir
        }

        copyAssetTree(context, "ui", targetDir)
        stampFile.writeText(stamp)
        return targetDir
    }

    private fun copyAssetTree(context: Context, assetPath: String, destDir: File) {
        destDir.mkdirs()
        val entries = context.assets.list(assetPath) ?: return
        for (entry in entries) {
            val childAsset = "$assetPath/$entry"
            val subEntries = context.assets.list(childAsset)
            val dest = File(destDir, entry)
            if (subEntries != null && subEntries.isNotEmpty()) {
                copyAssetTree(context, childAsset, dest)
            } else {
                context.assets.open(childAsset).use { input ->
                    dest.outputStream().use { output ->
                        input.copyTo(output)
                    }
                }
            }
        }
    }
}
