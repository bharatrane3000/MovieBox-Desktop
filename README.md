<div align="center">

# MultiCinema

**Android Phone, Android TV & Windows Desktop App to discover, stream, and download movies, web series, anime, custom streams, and live TV.**

[![License](https://img.shields.io/badge/license-MIT%2FApache--2.0-blue.svg?style=flat)](#license--attribution)

</div>

MultiCinema combines the [MovieBox-Tui](https://github.com/mesamirh/MovieBox-Tui) Rust core with an Android Phone & Android TV native shell (`Kotlin + Media3 ExoPlayer + Ad-Blocked WebView`), a dark-themed Windows Desktop UI (`WinForms + WebView2`), built-in media scrapers, resumable HTTP range downloads, and live IPTV playlists.

## Features

- **Discover & Multi-Provider Search:** Browse trending/top-rated catalogs and search across MovieBox, 4KHDHub, Dramachi, BDIX, WatchAnimeWorld, and Stremio Addons.
- **Full Movies (`4KHDHub`):** Dedicated **Full Movies** section with All Movies, Hindi / Bollywood, Hollywood, 4K HDR, Hindi Series, and Latest Releases categories plus `15m Preview` detection on preview-limited streams.
- **Anime (`WatchAnimeWorld`):** Dedicated **Anime** tab featuring Hindi, Tamil, Telugu, Bengali, Malayalam, and Kannada catalogs, Crunchyroll/Netflix filters, Nekomux Multi-Audio HLS playback, and direct MP4 downloads.
- **In-App Ad-Blocked Viewer (`HDPlay4u` & `HelloAnime`):** Open **HDPlay4u** and **HelloAnime** directly inside MultiCinema with zero external browser needed, fullscreen toggle, and native ad/popunder/redirect blocking.
- **Custom Stream Links & Live TV (IPTV):** Play, save, edit, and download direct `.m3u8` / `.mp4` / `.mkv` stream URLs and M3U IPTV playlists.
- **Library & Resumable Downloads:** Track Continue Watching, Watch History, Favorites, and pause/resume parallel chunked downloads.

## Download & Run (Android Phone, Android TV & Windows)

### Android TV & Android Phone (`.apk`)
1. Go to [**Releases**](https://github.com/bharatrane3000/MovieBox-Desktop/releases/latest) and pick the APK for your device:
   - **For Android TV / Google TV / Mi TV / Fire TV:** download **`MultiCinema-AndroidTV.apk`** (dedicated 10-foot TV layout, D-Pad spatial remote control, Leanback banner, ExoPlayer, and Ad-Blocked HDPlay4u/HelloAnime with virtual remote cursor).
   - **For Android Phone / Tablet:** download **`MultiCinema-Phone.apk`** (responsive mobile drawer & bottom nav bar, double-tap seek ExoPlayer, and touch Ad-Blocked web viewer).
2. Install the APK and open **MultiCinema**.
3. Built-in **ExoPlayer** supports double-tap / `-10s` / `+10s` seek, screen rotation, audio track switching (Hindi/Tamil/Telugu/English), subtitles, plus Ad-Blocked **HDPlay4u** & **HelloAnime** with touch or TV remote cursor.

### Windows (`MovieBox.exe`)
1. Go to [**Releases**](https://github.com/bharatrane3000/MovieBox-Desktop/releases/latest) and download **`MovieBox-Desktop-win-x64.zip`**.
2. Extract the ZIP folder anywhere on Windows 10 or Windows 11.
3. Double-click **`MovieBox.exe`** to start immediately.

### Requirements

- **Windows 10 / 11 (x64)** with Microsoft Edge WebView2 Runtime (pre-installed on Windows 11 and modern Windows 10).
- **Local Media Player:** Install [**VLC**](https://www.videolan.org/vlc/) or [**mpv**](https://mpv.io/) to play streams from Discover, Full Movies, Anime, Live TV, and Custom Stream Links. *(In-app HDPlay4u & HelloAnime playback works directly inside WebView2.)*

## Build From Source (Windows)

Prerequisites: [Rust](https://rustup.rs/) toolchain, [.NET 9 SDK](https://dotnet.microsoft.com/download/dotnet/9.0), and WebView2 Runtime.

```powershell
# 1. Build the Rust desktop server binary
cargo build --release --locked --bin moviebox-desktop-server

# 2. Publish the Windows desktop shell
dotnet publish desktop\MovieBoxDesktop.csproj -c Release -r win-x64 --no-self-contained -o desktop\publish

# 3. Install shortcuts & launch (optional)
.\desktop\install-desktop.ps1 -Launch
```

To build or run the original terminal UI (`moviebox-tui`):

```powershell
cargo build --release --locked --bin moviebox-tui
```

## License & Attribution

Based on [**mesamirh/MovieBox-Tui**](https://github.com/mesamirh/MovieBox-Tui), dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE).

## Disclaimer

This software does not host or store media. It indexes and plays publicly accessible third-party streams; users are responsible for complying with local laws.
