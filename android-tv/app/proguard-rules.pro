# Keep JNI entrypoints and Media3 reflection classes
-keep class com.moviebox.tv.NativeServer { *; }
-keepclassmembers class * {
    @android.webkit.JavascriptInterface <methods>;
}
