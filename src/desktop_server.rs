use std::collections::HashMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::animeworld::{self, AnimeWorldClient};
use crate::cache;
use crate::config::{self, Config};
use crate::download::{self, DownloadOutcome};
use crate::favorites::{FavoriteItem, FavoritesManager};
use crate::history::{HistoryManager, PendingPlaybackState, WatchHistoryItem};
use crate::logging;
use crate::models::{
    BrowseMetrics, BrowsePreset, CatalogItem, MediaDetails, PlaybackSource, ProviderKind, Release,
    SubtitleOption,
};
use crate::net;
use crate::player::{self, PlayerKind};
use crate::providers::ResolutionIntent;
use crate::providers::addons::{AddonClient, InstalledAddon};
use crate::providers::moviebox::clean_moviebox_title;
use crate::providers::tv::{Channel, M3UParser};
use crate::proxy;
use crate::service::{self, MovieBoxService};
use crate::tui::text::parse_duration_seconds;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
const MAX_HEADER_COUNT: usize = 64;

#[derive(Clone, Serialize)]
struct DownloadJobView {
    id: String,
    title: String,
    file_path: String,
    target_dir: String,
    url: String,
    headers: Vec<(String, String)>,
    subtitle_url: Option<String>,
    status: String,
    downloaded: u64,
    total: Option<u64>,
    bytes_per_second: f64,
    workers: usize,
    progress_pct: f64,
    error: Option<String>,
    created_at: u64,
}

struct DownloadJobEntry {
    view: DownloadJobView,
    cancel: Arc<AtomicBool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CustomStream {
    id: String,
    title: String,
    url: String,
    #[serde(default = "default_custom_category")]
    category: String,
    #[serde(default)]
    subtitle_url: Option<String>,
    #[serde(default)]
    referer: Option<String>,
    #[serde(default)]
    user_agent: Option<String>,
    #[serde(default)]
    created_at: u64,
}

fn default_custom_category() -> String {
    "Custom".to_string()
}

struct AppState {
    service: MovieBoxService,
    anime_client: AnimeWorldClient,
    config: Mutex<Config>,
    history: Mutex<HistoryManager>,
    favorites: Mutex<FavoritesManager>,
    addons: Mutex<Vec<InstalledAddon>>,
    tv_playlists: Mutex<Vec<String>>,
    tv_channels: Mutex<Vec<Channel>>,
    custom_streams: Mutex<Vec<CustomStream>>,
    downloads: Mutex<Vec<DownloadJobEntry>>,
    ui_dir: Option<PathBuf>,
    server_port: AtomicU16,
}

impl AppState {
    fn new(ui_dir: Option<PathBuf>) -> Self {
        let cfg = config::load();
        let history = HistoryManager::new();
        let favorites = FavoritesManager::new();
        let addons = config::load_addons();
        let tv_playlists = load_tv_playlists();
        let custom_streams = load_custom_streams();
        Self {
            service: MovieBoxService::new(),
            anime_client: AnimeWorldClient::new(),
            config: Mutex::new(cfg),
            history: Mutex::new(history),
            favorites: Mutex::new(favorites),
            addons: Mutex::new(addons),
            tv_playlists: Mutex::new(tv_playlists),
            tv_channels: Mutex::new(Vec::new()),
            custom_streams: Mutex::new(custom_streams),
            downloads: Mutex::new(Vec::new()),
            ui_dir,
            server_port: AtomicU16::new(0),
        }
    }

    fn port(&self) -> u16 {
        self.server_port.load(Ordering::Relaxed)
    }
}

struct HttpRequest {
    method: String,
    path: String,
    query: HashMap<String, String>,
    body: Vec<u8>,
}

struct HttpResponse {
    status: u16,
    status_text: &'static str,
    content_type: &'static str,
    cache_control: &'static str,
    body: Vec<u8>,
}

impl HttpResponse {
    fn json<T: Serialize>(status: u16, payload: &T) -> Self {
        let body = serde_json::to_vec(payload).unwrap_or_else(|_| b"{}".to_vec());
        Self {
            status,
            status_text: status_reason(status),
            content_type: "application/json; charset=utf-8",
            cache_control: "no-store",
            body,
        }
    }

    fn error(status: u16, message: impl Into<String>) -> Self {
        Self::json(
            status,
            &serde_json::json!({
                "ok": false,
                "error": message.into(),
            }),
        )
    }

    fn bytes(status: u16, content_type: &'static str, cache_control: &'static str, body: Vec<u8>) -> Self {
        Self {
            status,
            status_text: status_reason(status),
            content_type,
            cache_control,
            body,
        }
    }
}

fn status_reason(code: u16) -> &'static str {
    match code {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        _ => "OK",
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

const DEFAULT_TV_PLAYLISTS: &[&str] = &[
    "https://iptv-org.github.io/iptv/countries/in.m3u",
    "https://iptv-org.github.io/iptv/categories/movies.m3u",
    "https://iptv-org.github.io/iptv/categories/sports.m3u",
];

fn load_tv_playlists() -> Vec<String> {
    let Some(path) = config::tv_path() else {
        return DEFAULT_TV_PLAYLISTS.iter().map(|s| s.to_string()).collect();
    };
    if !path.exists() {
        let defaults: Vec<String> = DEFAULT_TV_PLAYLISTS.iter().map(|s| s.to_string()).collect();
        save_tv_playlists(&defaults);
        return defaults;
    }
    let Ok(content) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    let Ok(list) = serde_json::from_str::<Vec<String>>(&content) else {
        return Vec::new();
    };
    let mut seen = std::collections::HashSet::new();
    list.into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && seen.insert(s.clone()))
        .collect()
}

fn custom_streams_path() -> Option<PathBuf> {
    config::config_dir().map(|d| d.join("custom_streams.json"))
}

fn default_custom_streams() -> Vec<CustomStream> {
    let ts = now_secs();
    vec![
        CustomStream {
            id: "cs_movies_24h".to_string(),
            title: "24 Hour Free Movies (720p)".to_string(),
            url: "https://d1j2u714xk898n.cloudfront.net/scheduler/scheduleMaster/145.m3u8".to_string(),
            category: "Movies".to_string(),
            subtitle_url: None,
            referer: None,
            user_agent: None,
            created_at: ts,
        },
        CustomStream {
            id: "cs_movies_30a".to_string(),
            title: "30A TV Classic Movies (720p)".to_string(),
            url: "https://30a-tv.com/feeds/pzaz/30atvmovies.m3u8".to_string(),
            category: "Movies".to_string(),
            subtitle_url: None,
            referer: None,
            user_agent: None,
            created_at: ts,
        },
        CustomStream {
            id: "cs_music_9x_jhakaas".to_string(),
            title: "9X Jhakaas Live".to_string(),
            url: "https://amg01281-9xmediapvtltd-9xjhakaas-samsungin-ci2cs.amagi.tv/playlist/amg01281-9xmediapvtltd-9xjhakaas-samsungin/playlist.m3u8".to_string(),
            category: "Music".to_string(),
            subtitle_url: None,
            referer: None,
            user_agent: None,
            created_at: ts,
        },
        CustomStream {
            id: "cs_music_9x_tashan".to_string(),
            title: "9X Tashan Live".to_string(),
            url: "https://amg01281-9xmediapvtltd-9xtashan-samsungin-xz1sd.amagi.tv/playlist/amg01281-9xmediapvtltd-9xtashan-samsungin/playlist.m3u8".to_string(),
            category: "Music".to_string(),
            subtitle_url: None,
            referer: None,
            user_agent: None,
            created_at: ts,
        },
        CustomStream {
            id: "cs_news_4tv".to_string(),
            title: "4TV News Live".to_string(),
            url: "https://cdn.pishow.tv/ott/live/1007/master.m3u8".to_string(),
            category: "News".to_string(),
            subtitle_url: None,
            referer: None,
            user_agent: None,
            created_at: ts,
        },
    ]
}

fn load_custom_streams() -> Vec<CustomStream> {
    let Some(path) = custom_streams_path() else {
        return default_custom_streams();
    };
    if !path.exists() {
        let defaults = default_custom_streams();
        save_custom_streams(&defaults);
        return defaults;
    }
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<CustomStream>>(&s).ok())
        .unwrap_or_default()
}

fn save_custom_streams(streams: &[CustomStream]) {
    let Some(path) = custom_streams_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(streams) {
        let _ = cache::atomic_write_file(&path, json.as_bytes());
    }
}

fn save_tv_playlists(list: &[String]) {
    let Some(path) = config::tv_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(list) {
        let _ = cache::atomic_write_file(&path, json.as_bytes());
    }
}

fn resolve_ui_dir(explicit: Option<PathBuf>) -> Option<PathBuf> {
    if let Some(dir) = explicit.filter(|p| p.is_dir()) {
        return Some(dir);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            let beside_exe = parent.join("ui");
            if beside_exe.join("index.html").is_file() {
                return Some(beside_exe);
            }
        }
    }
    let dev_path = PathBuf::from("desktop").join("ui");
    if dev_path.join("index.html").is_file() {
        return Some(dev_path);
    }
    None
}

/// Starts the embedded HTTP server on a background thread (used by Android JNI).
pub fn start_embedded_server_blocking(
    ui_dir: PathBuf,
    android_paths: config::AndroidPaths,
) -> Result<String, String> {
    config::init_android_paths(android_paths);
    logging::init();

    let (tx, rx) = std::sync::mpsc::channel::<Result<String, String>>();
    std::thread::Builder::new()
        .name("moviebox-android-server".to_string())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    let _ = tx.send(Err(format!("Tokio runtime init failed: {e}")));
                    return;
                }
            };
            rt.block_on(async move {
                cache::clean_old_cache_background();
                match start_server("127.0.0.1", 0, Some(ui_dir)).await {
                    Ok((port, handle)) => {
                        let _ = tx.send(Ok(format!("http://127.0.0.1:{port}")));
                        let _ = handle.await;
                    }
                    Err(e) => {
                        let _ = tx.send(Err(format!("Server bind failed: {e}")));
                    }
                }
            });
        })
        .map_err(|e| format!("Failed to spawn server thread: {e}"))?;

    rx.recv_timeout(Duration::from_secs(15))
        .map_err(|_| "Timed out waiting for embedded MovieBox server".to_string())?
}

async fn start_server(
    bind_host: &str,
    requested_port: u16,
    explicit_ui_dir: Option<PathBuf>,
) -> std::io::Result<(u16, tokio::task::JoinHandle<()>)> {
    let ui_dir = resolve_ui_dir(explicit_ui_dir);
    let state = Arc::new(AppState::new(ui_dir));
    let addr: std::net::IpAddr = bind_host
        .parse()
        .unwrap_or(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST));
    let listener = TcpListener::bind((addr, requested_port)).await?;
    let port = listener.local_addr()?.port();
    state.server_port.store(port, Ordering::Relaxed);

    let handle = tokio::spawn(async move {
        loop {
            let (stream, _) = match listener.accept().await {
                Ok(conn) => conn,
                Err(err) => {
                    log::warn!("accept failed: {err}");
                    continue;
                }
            };
            let state = Arc::clone(&state);
            tokio::spawn(async move {
                if let Err(err) = handle_connection(stream, state).await {
                    log::debug!("http connection closed: {err}");
                }
            });
        }
    });

    Ok((port, handle))
}

pub async fn run_cli() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().collect();

    if let Some(pos) = args.iter().position(|a| a == "--proxy-for-vlc") {
        let target_url = args.get(pos + 1).cloned().unwrap_or_default();
        let sub_url = args.get(pos + 2).cloned().filter(|s| !s.is_empty());
        let max_height = args
            .get(pos + 3)
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|&h| h > 0);
        proxy::run_sidecar(target_url, sub_url, max_height).await;
        return Ok(());
    }

    let mut requested_port: u16 = 0;
    let mut bind_host = String::from("127.0.0.1");
    let mut explicit_ui_dir: Option<PathBuf> = None;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--port" if i + 1 < args.len() => {
                requested_port = args[i + 1].parse().unwrap_or(0);
                i += 2;
            }
            "--host" if i + 1 < args.len() => {
                bind_host = args[i + 1].clone();
                i += 2;
            }
            "--ui-dir" if i + 1 < args.len() => {
                explicit_ui_dir = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            _ => i += 1,
        }
    }

    logging::init();
    cache::clean_old_cache_background();

    let (port, handle) = start_server(&bind_host, requested_port, explicit_ui_dir).await?;
    let report_host = if bind_host == "0.0.0.0" {
        "127.0.0.1"
    } else {
        bind_host.as_str()
    };
    println!("READY http://{report_host}:{port}");
    let _ = std::io::stdout().flush();

    let _ = handle.await;
    Ok(())
}

async fn read_http_request(stream: &mut TcpStream) -> std::io::Result<Option<HttpRequest>> {
    let mut reader = BufReader::new(stream);
    let mut request_line = String::new();
    let bytes_read = reader.read_line(&mut request_line).await?;
    if bytes_read == 0 {
        return Ok(None);
    }
    let trimmed = request_line.trim_end_matches(['\r', '\n']);
    let mut parts = trimmed.split_whitespace();
    let method = parts.next().unwrap_or("").to_ascii_uppercase();
    let raw_target = parts.next().unwrap_or("/");

    let mut content_length: usize = 0;
    for _ in 0..MAX_HEADER_COUNT {
        let mut line = String::new();
        let n = reader.read_line(&mut line).await?;
        if n == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse().unwrap_or(0);
            }
        }
    }

    if content_length > MAX_BODY_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "body too large",
        ));
    }

    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        reader.read_exact(&mut body).await?;
    }

    let (raw_path, raw_query) = match raw_target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (raw_target, ""),
    };
    let path = percent_encoding::percent_decode_str(raw_path)
        .decode_utf8_lossy()
        .into_owned();
    let query: HashMap<String, String> = url::form_urlencoded::parse(raw_query.as_bytes())
        .into_owned()
        .collect();

    Ok(Some(HttpRequest {
        method,
        path,
        query,
        body,
    }))
}

async fn write_http_response(stream: &mut TcpStream, resp: HttpResponse) -> std::io::Result<()> {
    let header = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: {}\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type\r\nConnection: close\r\n\r\n",
        resp.status, resp.status_text, resp.content_type, resp.body.len(), resp.cache_control
    );
    stream.write_all(header.as_bytes()).await?;
    if !resp.body.is_empty() {
        stream.write_all(&resp.body).await?;
    }
    stream.flush().await
}

async fn handle_connection(mut stream: TcpStream, state: Arc<AppState>) -> std::io::Result<()> {
    let req = match read_http_request(&mut stream).await {
        Ok(Some(r)) => r,
        Ok(None) => return Ok(()),
        Err(err) => {
            let _ = write_http_response(&mut stream, HttpResponse::error(413, err.to_string())).await;
            return Ok(());
        }
    };

    if req.method == "OPTIONS" {
        return write_http_response(
            &mut stream,
            HttpResponse::bytes(204, "text/plain", "no-store", Vec::new()),
        )
        .await;
    }

    let resp = dispatch_request(req, state).await;
    write_http_response(&mut stream, resp).await
}

async fn dispatch_request(req: HttpRequest, state: Arc<AppState>) -> HttpResponse {
    if !req.path.starts_with("/api/") {
        return serve_static(&req.path, state.ui_dir.as_deref()).await;
    }

    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/api/health") => api_health(&state),
        ("GET", "/api/home") => api_home(&req, &state).await,
        ("GET", "/api/suggest") => api_suggest(&req, &state).await,
        ("GET", "/api/search") => api_search(&req, &state).await,
        ("GET", "/api/details") => api_details(&req, &state).await,
        ("GET", "/api/streams") => api_streams(&req, &state).await,
        ("GET", "/api/subtitles") => api_subtitles(&req, &state).await,
        ("GET", "/api/subtitle-file") => api_subtitle_file(&req, &state).await,
        ("GET", "/api/poster") => api_poster(&req, &state).await,
        ("POST", "/api/play") => api_play(&req, &state).await,
        ("POST", "/api/download") => api_download(&req, Arc::clone(&state)).await,
        ("GET", "/api/downloads") => api_downloads_list(&state),
        ("POST", "/api/downloads/action") => api_downloads_action(&req, Arc::clone(&state)).await,
        ("POST", "/api/downloads/play") => api_downloads_play(&req, &state).await,
        ("GET", "/api/library") => api_library(&state),
        ("POST", "/api/favorites/toggle") => api_favorites_toggle(&req, &state),
        ("POST", "/api/history/action") => api_history_action(&req, &state),
        ("POST", "/api/history/progress") => api_history_progress(&req, &state),
        ("GET", "/api/tv/channels") => api_tv_channels(&req, &state).await,
        ("POST", "/api/tv/playlists") => api_tv_playlists(&req, &state).await,
        ("POST", "/api/tv/play") => api_tv_play(&req, &state).await,
        ("GET", "/api/custom-streams") => api_custom_streams_get(&state),
        ("POST", "/api/custom-streams") => api_custom_streams_post(&req, &state),
        ("POST", "/api/custom-streams/play") => api_custom_streams_play(&req, &state).await,
        ("POST", "/api/custom-streams/download") => api_custom_streams_download(&req, Arc::clone(&state)),
        ("GET", "/api/anime/home") => api_anime_home(&req, &state).await,
        ("GET", "/api/anime/search") => api_anime_search(&req, &state).await,
        ("GET", "/api/anime/details") => api_anime_details(&req, &state).await,
        ("GET", "/api/anime/streams") => api_anime_streams(&req, &state).await,
        ("POST", "/api/anime/play") => api_anime_play(&req, &state).await,
        ("POST", "/api/anime/download") => api_anime_download(&req, Arc::clone(&state)).await,
        ("GET", "/api/fullmovies/home") => api_fullmovies_home(&req, &state).await,
        ("GET", "/api/settings") => api_settings_get(&state),
        ("POST", "/api/settings") => api_settings_post(&req, &state),
        ("POST", "/api/addons") => api_addons_post(&req, &state).await,
        ("POST", "/api/cache/clear") => api_cache_clear().await,
        ("POST", "/api/system/open-folder") => api_open_folder(&req, &state),
        ("POST", "/api/system/open-url") => api_open_url(&req),
        _ => HttpResponse::error(404, "Endpoint not found"),
    }
}

async fn serve_static(req_path: &str, ui_dir: Option<&Path>) -> HttpResponse {
    let Some(root) = ui_dir else {
        return HttpResponse::error(404, "UI directory not configured");
    };
    let rel = req_path.trim_start_matches('/');
    let rel = if rel.is_empty() { "index.html" } else { rel };
    if rel.contains("..") || rel.contains('\\') {
        return HttpResponse::error(403, "Invalid path");
    }

    let candidate = root.join(rel);
    let Ok(canon_root) = tokio::fs::canonicalize(root).await else {
        return HttpResponse::error(404, "UI directory missing");
    };
    let Ok(canon_file) = tokio::fs::canonicalize(&candidate).await else {
        return HttpResponse::error(404, "File not found");
    };
    if !canon_file.starts_with(&canon_root) {
        return HttpResponse::error(403, "Forbidden");
    }
    let Ok(bytes) = tokio::fs::read(&canon_file).await else {
        return HttpResponse::error(404, "Unable to read asset");
    };
    let content_type = match canon_file.extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js") => "application/javascript; charset=utf-8",
        Some("png") => "image/png",
        Some("ico") => "image/x-icon",
        Some("svg") => "image/svg+xml",
        Some("json") => "application/json; charset=utf-8",
        _ => "application/octet-stream",
    };
    HttpResponse::bytes(200, content_type, "no-cache", bytes)
}

fn is_android_runtime() -> bool {
    cfg!(target_os = "android") || config::android_paths().is_some()
}

fn is_android_client(requested: Option<&str>) -> bool {
    is_android_runtime()
        || matches!(
            requested.map(str::trim),
            Some(p) if p.eq_ignore_ascii_case("android_tv")
                || p.eq_ignore_ascii_case("android_external")
                || p.eq_ignore_ascii_case("remote")
        )
}

fn available_players_json() -> Vec<serde_json::Value> {
    if is_android_runtime() {
        return vec![
            serde_json::json!({
                "key": "android_tv",
                "label": "MovieBox TV Player (ExoPlayer)",
            }),
            serde_json::json!({
                "key": "android_external",
                "label": "External Android Player (VLC / MX / Nova)",
            }),
        ];
    }
    player::detect()
        .into_iter()
        .map(|p| {
            serde_json::json!({
                "key": p.config_key(),
                "label": p.label(),
            })
        })
        .collect()
}

fn api_health(state: &AppState) -> HttpResponse {
    let cfg = state.config.lock().unwrap().clone();
    let download_dir = service::resolve_download_dir(cfg.download_dir.as_deref().map(Path::new));
    let is_android = is_android_runtime();
    let is_tv = config::android_paths().is_some_and(|p| p.is_tv);
    HttpResponse::json(
        200,
        &serde_json::json!({
            "ok": true,
            "version": env!("CARGO_PKG_VERSION"),
            "platform": if is_android { "android" } else { std::env::consts::OS },
            "is_tv": is_tv,
            "players": available_players_json(),
            "default_player": cfg.default_player,
            "download_dir": download_dir.to_string_lossy(),
            "has_ytdlp": !is_android && player::find_in_path("yt-dlp").is_some(),
            "has_ffmpeg": !is_android && player::find_in_path("ffmpeg").is_some(),
        }),
    )
}

fn parse_preset(raw: Option<&str>) -> BrowsePreset {
    match raw.unwrap_or("trending").trim().to_ascii_lowercase().as_str() {
        "top_rated_all" | "rating" => BrowsePreset::TopRatedAllTime,
        "top_rated_recent" | "recent" => BrowsePreset::TopRatedRecent,
        "most_watched" | "popularity" => BrowsePreset::MostWatched,
        _ => BrowsePreset::Trending,
    }
}

fn compare_metric_opt(a: Option<f64>, b: Option<f64>) -> std::cmp::Ordering {
    match (a, b) {
        (Some(x), Some(y)) => y.partial_cmp(&x).unwrap_or(std::cmp::Ordering::Equal),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    }
}

async fn api_home(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let tab_id = req.query.get("tab").map(String::as_str).unwrap_or("2");
    let page: usize = req
        .query
        .get("page")
        .and_then(|s| s.parse().ok())
        .unwrap_or(1)
        .max(1);
    let preset = parse_preset(req.query.get("preset").map(String::as_str));

    let cached = {
        let t = tab_id.to_string();
        tokio::task::spawn_blocking(move || cache::get_homepage_cache_typed(&t, page))
            .await
            .ok()
            .flatten()
    };

    let (mut items, metrics): (Vec<CatalogItem>, HashMap<String, BrowseMetrics>) = match cached {
        Some(pair) => pair,
        None => match state.service.homepage(tab_id, page).await {
            Ok((items, metrics)) => {
                let t = tab_id.to_string();
                let ic = items.clone();
                let mc = metrics.clone();
                tokio::task::spawn_blocking(move || {
                    cache::set_homepage_cache_typed(&t, page, &(ic, mc));
                });
                (items, metrics)
            }
            Err(err) => {
                let t = tab_id.to_string();
                match tokio::task::spawn_blocking(move || cache::get_homepage_cache_stale(&t, page))
                    .await
                    .ok()
                    .flatten()
                {
                    Some(stale) => stale,
                    None => return HttpResponse::error(502, format!("Failed to load discover: {err}")),
                }
            }
        },
    };

    let metric = preset.metric();
    items.sort_by(|a, b| {
        let ma = metrics.get(&a.id.value).and_then(|m| m.value(metric));
        let mb = metrics.get(&b.id.value).and_then(|m| m.value(metric));
        compare_metric_opt(ma, mb)
    });

    let enriched_items: Vec<serde_json::Value> = items
        .iter()
        .map(|item| {
            let m = metrics.get(&item.id.value);
            serde_json::json!({
                "id": item.id.value,
                "provider": item.id.provider.cache_key(),
                "title": item.title,
                "media_type": item.media_type,
                "year": item.year,
                "poster_url": item.poster_url,
                "season_count": item.season_count,
                "rating": m.and_then(|v| v.rating),
                "trending": m.and_then(|v| v.trending),
            })
        })
        .collect();

    let continue_watching: Vec<WatchHistoryItem> = {
        let mut hist = state.history.lock().unwrap();
        hist.reconcile_pending_playback_states();
        let mut list: Vec<WatchHistoryItem> = hist
            .recent
            .iter()
            .filter(|i| i.is_in_progress())
            .cloned()
            .collect();
        list.sort_by_key(|i| std::cmp::Reverse(i.timestamp));
        list
    };

    HttpResponse::json(
        200,
        &serde_json::json!({
            "ok": true,
            "page": page,
            "preset": format!("{preset:?}"),
            "items": enriched_items,
            "continue_watching": continue_watching,
        }),
    )
}

async fn api_suggest(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let q = req.query.get("q").map(|s| s.trim()).unwrap_or("");
    if q.is_empty() {
        return HttpResponse::json(200, &serde_json::json!({ "ok": true, "suggestions": [] }));
    }
    match state.service.suggest(q).await {
        Ok(raw) => {
            let mut list = Vec::new();
            for title in raw.into_iter().take(12) {
                let clean = clean_moviebox_title(&title).to_string();
                if !clean.is_empty() && !list.contains(&clean) {
                    list.push(clean);
                }
            }
            HttpResponse::json(200, &serde_json::json!({ "ok": true, "suggestions": list }))
        }
        Err(_) => HttpResponse::json(200, &serde_json::json!({ "ok": true, "suggestions": [] })),
    }
}

async fn api_search(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let q = req.query.get("q").map(|s| s.trim()).unwrap_or("");
    if q.is_empty() {
        return HttpResponse::json(200, &serde_json::json!({ "ok": true, "items": [] }));
    }
    let provider = req
        .query
        .get("provider")
        .and_then(|p| ProviderKind::parse(p))
        .unwrap_or(ProviderKind::MovieBox);
    let page: usize = req
        .query
        .get("page")
        .and_then(|s| s.parse().ok())
        .unwrap_or(1)
        .max(1);
    let refresh = req.query.get("refresh").is_some_and(|v| v == "1" || v == "true");

    let items = if !refresh {
        let q_c = q.to_string();
        tokio::task::spawn_blocking(move || cache::get_provider_search_cache_typed(provider, &q_c, page))
            .await
            .ok()
            .flatten()
    } else {
        None
    };

    let items = match items {
        Some(cached) => cached,
        None => match state.service.search_typed(provider, q, page).await {
            Ok(res) => {
                let q_c = q.to_string();
                let res_c = res.clone();
                tokio::task::spawn_blocking(move || {
                    cache::set_provider_search_cache_typed(provider, &q_c, page, &res_c);
                });
                res
            }
            Err(err) => {
                let q_c = q.to_string();
                match tokio::task::spawn_blocking(move || {
                    cache::get_provider_search_cache_stale(provider, &q_c, page)
                })
                .await
                .ok()
                .flatten()
                {
                    Some(stale) => stale,
                    None => return HttpResponse::error(502, err.user_message(provider)),
                }
            }
        },
    };

    let serialized: Vec<serde_json::Value> = items
        .into_iter()
        .map(|item| {
            serde_json::json!({
                "id": item.id.value,
                "provider": item.id.provider.cache_key(),
                "title": item.title,
                "media_type": item.media_type,
                "year": item.year,
                "poster_url": item.poster_url,
                "season_count": item.season_count,
            })
        })
        .collect();

    HttpResponse::json(
        200,
        &serde_json::json!({
            "ok": true,
            "provider": provider.cache_key(),
            "page": page,
            "items": serialized,
        }),
    )
}

async fn api_details(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let Some(id) = req.query.get("id").filter(|s| !s.trim().is_empty()) else {
        return HttpResponse::error(400, "Missing id");
    };
    let provider = req
        .query
        .get("provider")
        .and_then(|p| ProviderKind::parse(p))
        .unwrap_or(ProviderKind::MovieBox);
    let refresh = req.query.get("refresh").is_some_and(|v| v == "1" || v == "true");

    let cached = if !refresh {
        let id_c = id.clone();
        tokio::task::spawn_blocking(move || cache::get_provider_details_cache_typed(provider, &id_c))
            .await
            .ok()
            .flatten()
    } else {
        None
    };

    let details: MediaDetails = match cached {
        Some(d) => d,
        None => match state.service.details_typed(provider, id).await {
            Ok(d) => {
                let id_c = id.clone();
                let d_c = d.clone();
                tokio::task::spawn_blocking(move || {
                    cache::set_provider_details_cache_typed(provider, &id_c, &d_c);
                });
                d
            }
            Err(err) => {
                let id_c = id.clone();
                match tokio::task::spawn_blocking(move || {
                    cache::get_provider_details_cache_stale(provider, &id_c)
                })
                .await
                .ok()
                .flatten()
                {
                    Some(stale) => stale,
                    None => return HttpResponse::error(502, err.user_message(provider)),
                }
            }
        },
    };

    let year_str = details.year.clone().unwrap_or_default();
    let (is_favorite, history_item, watched_episodes) = lookup_library_state(
        state,
        provider.cache_key(),
        &details.id.value,
        &details.title,
        details.is_series(),
        &year_str,
    );

    HttpResponse::json(
        200,
        &serde_json::json!({
            "ok": true,
            "details": details,
            "is_favorite": is_favorite,
            "history_item": history_item,
            "watched_episodes": watched_episodes,
        }),
    )
}

async fn api_streams(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let Some(id) = req.query.get("id").filter(|s| !s.trim().is_empty()) else {
        return HttpResponse::error(400, "Missing id");
    };
    let provider = req
        .query
        .get("provider")
        .and_then(|p| ProviderKind::parse(p))
        .unwrap_or(ProviderKind::MovieBox);
    let season: usize = req
        .query
        .get("season")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let episode: usize = req
        .query
        .get("episode")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let is_series = req.query.get("is_series").is_some_and(|v| v == "1" || v == "true")
        || (season > 0 && episode > 0);
    let refresh = req.query.get("refresh").is_some_and(|v| v == "1" || v == "true");

    let cached = if !refresh {
        let id_c = id.clone();
        tokio::task::spawn_blocking(move || {
            cache::get_provider_stream_cache_typed(provider, &id_c, season, episode)
        })
        .await
        .ok()
        .flatten()
    } else {
        None
    };

    let mut releases = match cached {
        Some(list) if !list.is_empty() => list,
        _ => {
            let res: Result<Vec<Release>, String> = match provider {
                ProviderKind::Addons => {
                    let addons = state.addons.lock().unwrap().clone();
                    state
                        .service
                        .aggregate_addon_streams(&addons, id, season, episode, is_series)
                        .await
                        .map(|(rels, _)| rels)
                }
                _ => state
                    .service
                    .episode_streams(provider, id, season, episode)
                    .await
                    .map_err(|e| e.user_message(provider)),
            };
            match res {
                Ok(list) => {
                    if !list.is_empty() {
                        let id_c = id.clone();
                        let list_c = list.clone();
                        tokio::task::spawn_blocking(move || {
                            cache::set_provider_stream_cache_typed(
                                provider, &id_c, season, episode, &list_c,
                            );
                        });
                    }
                    list
                }
                Err(msg) => return HttpResponse::error(502, msg),
            }
        }
    };

    releases.sort_by_key(|r| std::cmp::Reverse(r.resolution_u64()));

    let mut subtitles: Vec<SubtitleOption> = Vec::new();
    if provider == ProviderKind::MovieBox {
        if let Some(rid) = releases.iter().find_map(|r| r.resource_id.clone()) {
            let siblings: Vec<String> = req
                .query
                .get("siblings")
                .map(|s| {
                    s.split(',')
                        .map(str::trim)
                        .filter(|v| !v.is_empty())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            if let Ok(Ok(subs)) = tokio::time::timeout(
                Duration::from_secs(10),
                state
                    .service
                    .get_ext_captions(id, &rid, &siblings, season, episode),
            )
            .await
            {
                subtitles = subs;
            }
        }
    }

    HttpResponse::json(
        200,
        &serde_json::json!({
            "ok": true,
            "releases": releases,
            "subtitles": subtitles,
        }),
    )
}

async fn api_subtitles(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let subject_id = req.query.get("subject_id").map(String::as_str).unwrap_or("");
    let resource_id = req.query.get("resource_id").map(String::as_str).unwrap_or("");
    if subject_id.is_empty() || resource_id.is_empty() {
        return HttpResponse::json(200, &serde_json::json!({ "ok": true, "subtitles": [] }));
    }
    let season: usize = req.query.get("season").and_then(|s| s.parse().ok()).unwrap_or(0);
    let episode: usize = req.query.get("episode").and_then(|s| s.parse().ok()).unwrap_or(0);
    let siblings: Vec<String> = req
        .query
        .get("siblings")
        .map(|s| {
            s.split(',')
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();

    match state
        .service
        .get_ext_captions(subject_id, resource_id, &siblings, season, episode)
        .await
    {
        Ok(subs) => HttpResponse::json(200, &serde_json::json!({ "ok": true, "subtitles": subs })),
        Err(_) => HttpResponse::json(200, &serde_json::json!({ "ok": true, "subtitles": [] })),
    }
}

async fn api_subtitle_file(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let Some(sub_url) = req.query.get("url").map(|s| s.trim()).filter(|u| net::is_http_url(u)) else {
        return HttpResponse::error(400, "Invalid subtitle URL");
    };
    let mut headers = Vec::new();
    if let Some(referer) = req.query.get("ref").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        headers.push(("Referer".to_string(), referer.to_string()));
    }
    let client = build_download_client(
        &headers,
        state.service.user_agent(),
        state.service.http_client(),
    );
    let resp = match client.get(sub_url).send().await {
        Ok(r) if r.status().is_success() => r,
        Ok(r) => return HttpResponse::error(502, format!("Subtitle upstream returned {}", r.status())),
        Err(e) => return HttpResponse::error(502, format!("Subtitle fetch failed: {e}")),
    };
    let bytes = match net::read_capped(resp, 4 * 1024 * 1024).await {
        Ok(b) => b,
        Err(e) => return HttpResponse::error(502, e),
    };
    let text_prefix = String::from_utf8_lossy(&bytes[..bytes.len().min(64)]);
    let content_type = if text_prefix.trim_start().starts_with("WEBVTT")
        || sub_url.to_ascii_lowercase().contains(".vtt")
    {
        "text/vtt; charset=utf-8"
    } else {
        "application/x-subrip; charset=utf-8"
    };
    HttpResponse::bytes(200, content_type, "public, max-age=3600", bytes)
}

async fn api_poster(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let Some(url) = req.query.get("url").filter(|u| net::is_http_url(u)) else {
        return HttpResponse::error(400, "Invalid poster URL");
    };
    let key = cache::md5_hex(url);
    let key_c = key.clone();
    let bytes = match tokio::task::spawn_blocking(move || {
        cache::get_namespaced_image_cache("desktop_posters", &key_c)
    })
    .await
    .ok()
    .flatten()
    {
        Some(cached) => cached,
        None => match state.service.fetch_poster_bytes(url).await {
            Some(raw) => {
                let raw_c = raw.clone();
                tokio::task::spawn_blocking(move || {
                    cache::set_namespaced_image_cache("desktop_posters", &key, &raw_c);
                });
                raw
            }
            None => return HttpResponse::error(404, "Poster unavailable"),
        },
    };

    let content_type = if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
        "image/png"
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        "image/webp"
    } else {
        "image/jpeg"
    };
    HttpResponse::bytes(200, content_type, "public, max-age=86400", bytes)
}

#[derive(Deserialize)]
struct PlayRequest {
    provider: Option<String>,
    subject_id: Option<String>,
    title: Option<String>,
    cover_url: Option<String>,
    is_series: Option<bool>,
    release_year: Option<String>,
    duration: Option<String>,
    season: Option<usize>,
    episode: Option<usize>,
    release: Release,
    mirror_index: Option<usize>,
    subtitle_url: Option<String>,
    player: Option<String>,
}

async fn resolve_mirror_source(
    state: &AppState,
    mut release: Release,
    mirror_index: Option<usize>,
    intent: ResolutionIntent,
) -> Result<PlaybackSource, String> {
    if release.mirrors.is_empty() {
        return Err("No playable mirrors found for this release.".to_string());
    }
    if let Some(idx) = mirror_index {
        if idx < release.mirrors.len() && idx != 0 {
            release.mirrors.swap(0, idx);
        }
    }
    let first = release.mirrors[0].clone();
    let max_height = Some(release.resolution_u64()).filter(|&h| h > 0);

    if release.provider == ProviderKind::FourKHdHub && !first.direct_file {
        return tokio::time::timeout(
            Duration::from_secs(25),
            state.service.resolve_fourk_release(&release, intent),
        )
        .await
        .map_err(|_| "4KHDHub mirror resolution timed out.".to_string())?
        .map_err(|e| e.user_message(ProviderKind::FourKHdHub));
    }

    Ok(PlaybackSource {
        provider: release.provider,
        url: first.resolver_url,
        headers: first.headers,
        subtitle: None,
        source_label: first.label,
        max_height,
    })
}

fn select_player(requested: Option<&str>, cfg: &Config, headers: &[(String, String)]) -> Result<PlayerKind, String> {
    let available = player::detect();
    if available.is_empty() {
        return Err("No supported media player (mpv or VLC) found on this PC.".to_string());
    }

    let preferred = requested
        .filter(|s| !s.trim().is_empty() && !s.eq_ignore_ascii_case("auto"))
        .and_then(PlayerKind::parse)
        .or_else(|| {
            cfg.default_player
                .as_deref()
                .filter(|s| !s.eq_ignore_ascii_case("auto"))
                .and_then(PlayerKind::parse)
        });

    if let Some(p) = preferred {
        if available.contains(&p) && player::supports_headers(p, headers) {
            return Ok(p);
        }
    }

    available
        .into_iter()
        .find(|&p| player::supports_headers(p, headers))
        .ok_or_else(|| "No installed player supports this stream's custom headers.".to_string())
}

async fn launch_stream_player(
    state: &AppState,
    kind: PlayerKind,
    stream_url: &str,
    headers: &[(String, String)],
    subtitle_url: Option<String>,
    preferred_sub_name: &str,
    resume_seconds: Option<u64>,
    max_height: Option<u64>,
    history_item: Option<WatchHistoryItem>,
) -> Result<(), String> {
    if matches!(kind, PlayerKind::Mpv) {
        if let Some(item) = &history_item {
            if let Some(state_path) = player::tracker::state_file_path(
                &item.provider,
                &item.subject_id,
                item.season,
                item.episode,
            ) {
                let initial = PendingPlaybackState::from_item(
                    item,
                    resume_seconds.unwrap_or(0),
                    item.duration_seconds,
                    false,
                );
                if let Ok(json) = serde_json::to_string(&initial) {
                    let _ = std::fs::write(state_path, json);
                }
            }
        }
    }

    let subtitle_url = subtitle_url.filter(|s| !s.trim().is_empty());
    let local_sub = if let Some(sub_url) = &subtitle_url {
        state
            .service
            .download_subtitle_file(sub_url, headers, Some(preferred_sub_name))
            .await
            .ok()
            .map(|p| p.to_string_lossy().into_owned())
    } else {
        None
    };

    let is_dash = player::is_dash_url(stream_url);
    let has_extra_headers = headers.iter().any(|(name, _)| {
        !name.eq_ignore_ascii_case("referer") && !name.eq_ignore_ascii_case("user-agent")
    });
    let needs_proxy = is_dash || (matches!(kind, PlayerKind::Vlc) && has_extra_headers);

    let mut sidecar_child = None;
    let effective_link = if needs_proxy {
        let link_c = stream_url.to_string();
        let headers_c = headers.to_vec();
        match tokio::task::spawn_blocking(move || proxy::spawn_sidecar(&link_c, &headers_c, None, max_height))
            .await
            .unwrap_or_else(|e| Err(e.to_string()))
        {
            Ok((local_url, child)) => {
                sidecar_child = Some(child);
                local_url
            }
            Err(err) => {
                if matches!(kind, PlayerKind::Mpv) {
                    log::warn!("sidecar failed ({err}), using direct url");
                    stream_url.to_string()
                } else {
                    return Err(format!("Stream proxy failed: {err}"));
                }
            }
        }
    } else {
        stream_url.to_string()
    };

    let effective_sub = local_sub.or_else(|| {
        if matches!(kind, PlayerKind::Mpv) {
            subtitle_url
        } else {
            None
        }
    });

    let tracker_opts = history_item
        .as_ref()
        .map(|i| (i.provider.clone(), i.subject_id.clone(), i.season, i.episode));
    let tracker_ref = tracker_opts
        .as_ref()
        .map(|(p, s, se, ep)| (p.as_str(), s.as_str(), *se, *ep));

    let mut cmd = player::command(
        kind,
        &effective_link,
        effective_sub.as_deref(),
        headers,
        Some((1280, 720)),
        resume_seconds,
        tracker_ref,
        max_height,
    );
    cmd.stdin(std::process::Stdio::null());
    cmd.stdout(std::process::Stdio::null());
    cmd.stderr(std::process::Stdio::null());
    player::configure_detached_process(&mut cmd);

    match cmd.spawn() {
        Ok(mut child) => {
            let start_time = std::time::Instant::now();
            tokio::task::spawn_blocking(move || {
                let _ = child.wait();
                if let Some(mut sc) = sidecar_child {
                    let _ = sc.kill();
                    let _ = sc.wait();
                }
                if !matches!(kind, PlayerKind::Mpv) {
                    if let Some(mut item) = history_item {
                        let elapsed = start_time.elapsed().as_secs();
                        if elapsed >= 30 {
                            let progress = resume_seconds.unwrap_or(0).saturating_add(elapsed);
                            let mut hist = HistoryManager::new();
                            let completed = item
                                .duration_seconds
                                .is_some_and(|d| d > 0 && progress >= (d as f64 * 0.90) as u64);
                            if let Some(d) = item.duration_seconds {
                                item.progress_seconds = progress.min(d);
                            } else {
                                item.progress_seconds = progress;
                            }
                            hist.update_progress(item.clone(), item.progress_seconds, item.duration_seconds, completed);
                        }
                    }
                }
            });
            Ok(())
        }
        Err(err) => {
            if let Some(mut sc) = sidecar_child {
                let _ = sc.kill();
                let _ = sc.wait();
            }
            Err(format!("Failed to launch {}: {err}", kind.label()))
        }
    }
}

fn build_subtitle_proxy_url(port: u16, sub_url: &str, headers: &[(String, String)]) -> String {
    let mut ser = url::form_urlencoded::Serializer::new(String::new());
    ser.append_pair("url", sub_url);
    if let Some((_, referer)) = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("referer")) {
        ser.append_pair("ref", referer);
    }
    let query = ser.finish();
    format!("http://127.0.0.1:{port}/api/subtitle-file?{query}")
}

fn resolve_android_player_mode(requested: Option<&str>, cfg: &Config) -> (&'static str, &'static str) {
    let raw = requested
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"))
        .or_else(|| {
            cfg.default_player
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"))
        });
    if matches!(raw, Some(p) if p.eq_ignore_ascii_case("android_external") || p.eq_ignore_ascii_case("android")) {
        ("android_external", "External Android Player")
    } else {
        ("android_tv", "MovieBox TV Player")
    }
}

async fn launch_or_resolve_playback(
    state: &AppState,
    requested_player: Option<&str>,
    cfg: &Config,
    stream_url: &str,
    headers: &[(String, String)],
    subtitle_url: Option<String>,
    preferred_sub_name: &str,
    resume_seconds: Option<u64>,
    max_height: Option<u64>,
    history_item: Option<WatchHistoryItem>,
) -> Result<serde_json::Value, String> {
    if is_android_client(requested_player) {
        let (mode, label) = resolve_android_player_mode(requested_player, cfg);
        let need_proxy =
            player::is_dash_url(stream_url) || (mode == "android_external" && !headers.is_empty());
        let effective_link = if need_proxy {
            proxy::start_embedded_proxy(stream_url, headers, None, max_height)
                .await
                .unwrap_or_else(|err| {
                    log::warn!("embedded proxy failed ({err}); falling back to direct stream URL");
                    stream_url.to_string()
                })
        } else {
            stream_url.to_string()
        };
        let subtitle_proxy_url = subtitle_url
            .filter(|s| !s.trim().is_empty())
            .map(|s| build_subtitle_proxy_url(state.port(), &s, headers));

        return Ok(serde_json::json!({
            "ok": true,
            "player": label,
            "playback_mode": mode,
            "stream_url": effective_link,
            "headers": headers,
            "subtitle_url": subtitle_proxy_url,
            "title": preferred_sub_name,
            "resumed_from_seconds": resume_seconds.unwrap_or(0),
            "history": history_item.as_ref().map(|h| serde_json::json!({
                "provider": h.provider,
                "subject_id": h.subject_id,
                "title": h.title,
                "cover_url": h.cover_url,
                "release_year": h.release_year,
                "is_series": h.stype == 2,
                "season": h.season,
                "episode": h.episode,
                "duration_seconds": h.duration_seconds,
                "stream_filename": h.stream_filename,
            })),
        }));
    }

    let kind = select_player(requested_player, cfg, headers)?;
    launch_stream_player(
        state,
        kind,
        stream_url,
        headers,
        subtitle_url,
        preferred_sub_name,
        resume_seconds,
        max_height,
        history_item,
    )
    .await?;

    Ok(serde_json::json!({
        "ok": true,
        "player": kind.label(),
        "playback_mode": "desktop",
        "resumed_from_seconds": resume_seconds.unwrap_or(0),
    }))
}

async fn api_play(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let payload: PlayRequest = match serde_json::from_slice(&req.body) {
        Ok(p) => p,
        Err(e) => return HttpResponse::error(400, format!("Invalid JSON: {e}")),
    };

    let source = match resolve_mirror_source(
        state,
        payload.release.clone(),
        payload.mirror_index,
        ResolutionIntent::Playback,
    )
    .await
    {
        Ok(s) => s,
        Err(msg) => return HttpResponse::error(502, msg),
    };

    if !net::is_http_url(&source.url) {
        return HttpResponse::error(400, "Only HTTP/HTTPS streams are supported.");
    }

    let cfg = state.config.lock().unwrap().clone();
    if !is_android_client(payload.player.as_deref()) {
        if let Err(msg) = select_player(payload.player.as_deref(), &cfg, &source.headers) {
            return HttpResponse::error(400, msg);
        }
    }

    let provider_key = payload
        .provider
        .unwrap_or_else(|| payload.release.provider.cache_key().to_string());
    let subject_id = payload.subject_id.unwrap_or_default();
    let raw_title = payload
        .title
        .unwrap_or_else(|| payload.release.filename.clone());
    let title = {
        let cleaned = clean_moviebox_title(&raw_title);
        if cleaned.trim().is_empty() {
            raw_title.clone()
        } else {
            cleaned.to_string()
        }
    };
    let is_series = payload.is_series.unwrap_or(false);
    let season = if is_series { payload.season.unwrap_or(1) } else { 0 };
    let episode = if is_series { payload.episode.unwrap_or(1) } else { 0 };
    let duration_seconds = payload
        .duration
        .as_deref()
        .and_then(parse_duration_seconds);

    let (history_item, resume_seconds) = prepare_history_and_resume(
        state,
        &provider_key,
        &subject_id,
        &title,
        payload.cover_url.clone(),
        payload.release_year.as_deref().unwrap_or_default(),
        is_series,
        season,
        episode,
        duration_seconds,
        Some(payload.release.filename.clone()),
    );

    let preferred_sub_name = if season > 0 || episode > 0 {
        format!("{title} - S{season:02}E{episode:02}")
    } else {
        title.clone()
    };

    match launch_or_resolve_playback(
        state,
        payload.player.as_deref(),
        &cfg,
        &source.url,
        &source.headers,
        payload.subtitle_url,
        &preferred_sub_name,
        resume_seconds,
        source.max_height,
        history_item,
    )
    .await
    {
        Ok(json_resp) => HttpResponse::json(200, &json_resp),
        Err(msg) => HttpResponse::error(500, msg),
    }
}

#[derive(Deserialize)]
struct DownloadRequest {
    title: Option<String>,
    is_series: Option<bool>,
    season: Option<usize>,
    episode: Option<usize>,
    release: Release,
    mirror_index: Option<usize>,
    subtitle_url: Option<String>,
}

fn build_download_client(headers: &[(String, String)], default_ua: &str, fallback: &reqwest::Client) -> reqwest::Client {
    let mut builder = net::http_client_builder_base()
        .connect_timeout(Duration::from_secs(15))
        .tcp_keepalive(Duration::from_secs(30))
        .pool_max_idle_per_host(32);

    let mut has_ua = false;
    let mut header_map = reqwest::header::HeaderMap::new();
    for (k, v) in headers {
        if k.eq_ignore_ascii_case("user-agent") {
            has_ua = true;
            builder = builder.user_agent(v);
        } else if let (Ok(name), Ok(val)) = (
            reqwest::header::HeaderName::from_bytes(k.as_bytes()),
            reqwest::header::HeaderValue::from_str(v),
        ) {
            header_map.insert(name, val);
        }
    }
    if !has_ua {
        builder = builder.user_agent(default_ua);
    }
    builder
        .default_headers(header_map)
        .build()
        .unwrap_or_else(|_| fallback.clone())
}

fn spawn_download_worker(state: Arc<AppState>, job_id: String) {
    let (url, headers, dest_path, subtitle_url, cancel) = {
        let jobs = state.downloads.lock().unwrap();
        let Some(job) = jobs.iter().find(|j| j.view.id == job_id) else {
            return;
        };
        (
            job.view.url.clone(),
            job.view.headers.clone(),
            PathBuf::from(&job.view.file_path),
            job.view.subtitle_url.clone(),
            Arc::clone(&job.cancel),
        )
    };

    tokio::spawn(async move {
        if let Some(parent) = dest_path.parent() {
            if let Err(e) = tokio::fs::create_dir_all(parent).await {
                update_job(&state, &job_id, |v| {
                    v.status = "error".to_string();
                    v.error = Some(format!("Failed to create folder: {e}"));
                });
                return;
            }
        }

        if let Some(sub_url) = subtitle_url.filter(|s| !s.trim().is_empty()) {
            let ext = service::subtitle_extension_from_url(&sub_url);
            let sub_path = dest_path.with_extension(ext);
            if !sub_path.exists() {
                if let Ok(resp) = state.service.http_client().get(&sub_url).send().await {
                    if resp.status().is_success() {
                        if let Ok(bytes) = resp.bytes().await {
                            let _ = tokio::fs::write(&sub_path, bytes).await;
                        }
                    }
                }
            }
        }

        let clean_url = url.split('?').next().unwrap_or(&url);
        if player::is_dash_url(&url) || clean_url.to_ascii_lowercase().ends_with(".m3u8") {
            let Some(ytdlp) = player::find_in_path("yt-dlp") else {
                update_job(&state, &job_id, |v| {
                    v.status = "error".to_string();
                    v.error = Some("HLS/DASH stream download requires yt-dlp and ffmpeg in PATH.".to_string());
                });
                return;
            };
            if player::find_in_path("ffmpeg").is_none() {
                update_job(&state, &job_id, |v| {
                    v.status = "error".to_string();
                    v.error = Some("HLS/DASH stream download requires ffmpeg in PATH.".to_string());
                });
                return;
            }
            let mut cmd = tokio::process::Command::new(ytdlp);
            cmd.args(["-o", &dest_path.to_string_lossy(), "--no-part"]);
            for (k, v) in &headers {
                cmd.args(["--add-header", &format!("{k}: {v}")]);
            }
            cmd.arg(&url);
            #[cfg(windows)]
            cmd.creation_flags(player::CREATE_NO_WINDOW);
            match cmd.status().await {
                Ok(s) if s.success() => update_job(&state, &job_id, |v| {
                    v.status = "completed".to_string();
                    v.progress_pct = 100.0;
                }),
                Ok(s) => update_job(&state, &job_id, |v| {
                    v.status = "error".to_string();
                    v.error = Some(format!("yt-dlp exited with code {:?}", s.code()));
                }),
                Err(e) => update_job(&state, &job_id, |v| {
                    v.status = "error".to_string();
                    v.error = Some(format!("yt-dlp launch failed: {e}"));
                }),
            }
            return;
        }

        let client = build_download_client(
            &headers,
            state.service.user_agent(),
            state.service.http_client(),
        );
        let state_prog = Arc::clone(&state);
        let id_prog = job_id.clone();

        let result = download::download(&client, &url, &dest_path, cancel, |prog| {
            let pct = if let Some(total) = prog.total.filter(|&t| t > 0) {
                ((prog.downloaded as f64 / total as f64) * 100.0).clamp(0.0, 100.0)
            } else {
                0.0
            };
            update_job(&state_prog, &id_prog, |v| {
                v.status = "downloading".to_string();
                v.downloaded = prog.downloaded;
                v.total = prog.total;
                v.bytes_per_second = prog.bytes_per_second;
                v.workers = prog.workers;
                v.progress_pct = pct;
            });
        })
        .await;

        match result {
            Ok(DownloadOutcome::Completed { bytes }) => update_job(&state, &job_id, |v| {
                v.status = "completed".to_string();
                v.downloaded = bytes;
                v.total = Some(bytes);
                v.bytes_per_second = 0.0;
                v.progress_pct = 100.0;
            }),
            Ok(DownloadOutcome::Paused { bytes }) => update_job(&state, &job_id, |v| {
                v.status = "paused".to_string();
                v.downloaded = bytes;
                v.bytes_per_second = 0.0;
            }),
            Err(err) => update_job(&state, &job_id, |v| {
                v.status = "error".to_string();
                v.bytes_per_second = 0.0;
                v.error = Some(err.user_message());
            }),
        }
    });
}

fn update_job<F: FnOnce(&mut DownloadJobView)>(state: &AppState, job_id: &str, f: F) {
    let mut jobs = state.downloads.lock().unwrap();
    if let Some(job) = jobs.iter_mut().find(|j| j.view.id == job_id) {
        f(&mut job.view);
    }
}

fn enqueue_download_job(
    state: Arc<AppState>,
    raw_title: &str,
    is_series: bool,
    season: usize,
    episode: usize,
    url: String,
    headers: Vec<(String, String)>,
    size_bytes: Option<u64>,
    subtitle_url: Option<String>,
) -> Result<DownloadJobView, String> {
    if !net::is_http_url(&url) {
        return Err("Only HTTP/HTTPS stream URLs can be downloaded.".to_string());
    }
    let clean_title = clean_moviebox_title(raw_title);
    let safe_title = download::safe_file_stem(if clean_title.trim().is_empty() {
        raw_title
    } else {
        clean_title
    });

    let ext = url
        .split('?')
        .next()
        .and_then(|p| p.rsplit('.').next())
        .filter(|e| matches!(e.to_ascii_lowercase().as_str(), "mp4" | "mkv" | "webm" | "ts"))
        .unwrap_or("mp4")
        .to_ascii_lowercase();

    let cfg_dir = state.config.lock().unwrap().download_dir.clone();
    let base_dir = service::resolve_download_dir(cfg_dir.as_deref().map(Path::new));
    let (target_dir, base_name) =
        download::resolve_media_target(&base_dir, &safe_title, is_series, season, episode);
    let destination = target_dir.join(format!("{base_name}.{ext}"));

    if destination.exists() {
        return Err(format!("{base_name}.{ext} already exists on disk."));
    }

    let id = format!(
        "dl_{}_{}",
        now_secs(),
        cache::md5_hex(&destination.to_string_lossy())[..8].to_string()
    );
    let cancel = Arc::new(AtomicBool::new(false));
    let view = DownloadJobView {
        id: id.clone(),
        title: base_name,
        file_path: destination.to_string_lossy().into_owned(),
        target_dir: target_dir.to_string_lossy().into_owned(),
        url,
        headers,
        subtitle_url: subtitle_url.filter(|s| !s.trim().is_empty()),
        status: "downloading".to_string(),
        downloaded: 0,
        total: size_bytes,
        bytes_per_second: 0.0,
        workers: 1,
        progress_pct: 0.0,
        error: None,
        created_at: now_secs(),
    };

    {
        let mut jobs = state.downloads.lock().unwrap();
        jobs.insert(0, DownloadJobEntry { view: view.clone(), cancel });
    }
    spawn_download_worker(state, id);
    Ok(view)
}

async fn api_download(req: &HttpRequest, state: Arc<AppState>) -> HttpResponse {
    let payload: DownloadRequest = match serde_json::from_slice(&req.body) {
        Ok(p) => p,
        Err(e) => return HttpResponse::error(400, format!("Invalid JSON: {e}")),
    };

    let source = match resolve_mirror_source(
        &state,
        payload.release.clone(),
        payload.mirror_index,
        ResolutionIntent::Download,
    )
    .await
    {
        Ok(s) => s,
        Err(msg) => return HttpResponse::error(502, msg),
    };

    let raw_title = payload
        .title
        .unwrap_or_else(|| payload.release.filename.clone());
    let is_series = payload.is_series.unwrap_or(false);
    let season = if is_series { payload.season.unwrap_or(1) } else { 0 };
    let episode = if is_series { payload.episode.unwrap_or(1) } else { 0 };

    match enqueue_download_job(
        state,
        &raw_title,
        is_series,
        season,
        episode,
        source.url,
        source.headers,
        payload.release.size_bytes,
        payload.subtitle_url,
    ) {
        Ok(view) => HttpResponse::json(200, &serde_json::json!({ "ok": true, "job": view })),
        Err(msg) => HttpResponse::error(400, msg),
    }
}

fn api_downloads_list(state: &AppState) -> HttpResponse {
    let jobs = state.downloads.lock().unwrap();
    let list: Vec<&DownloadJobView> = jobs.iter().map(|j| &j.view).collect();
    HttpResponse::json(200, &serde_json::json!({ "ok": true, "jobs": list }))
}

#[derive(Deserialize)]
struct DownloadActionReq {
    id: Option<String>,
    action: String,
}

async fn api_downloads_action(req: &HttpRequest, state: Arc<AppState>) -> HttpResponse {
    let payload: DownloadActionReq = match serde_json::from_slice(&req.body) {
        Ok(p) => p,
        Err(e) => return HttpResponse::error(400, format!("Invalid JSON: {e}")),
    };

    match payload.action.as_str() {
        "pause" => {
            if let Some(id) = payload.id {
                let jobs = state.downloads.lock().unwrap();
                if let Some(job) = jobs.iter().find(|j| j.view.id == id) {
                    job.cancel.store(true, Ordering::SeqCst);
                }
            }
        }
        "resume" => {
            if let Some(id) = payload.id {
                let should_spawn = {
                    let mut jobs = state.downloads.lock().unwrap();
                    if let Some(job) = jobs.iter_mut().find(|j| j.view.id == id) {
                        if job.view.status == "paused" || job.view.status == "error" {
                            job.cancel.store(false, Ordering::SeqCst);
                            job.view.status = "downloading".to_string();
                            job.view.error = None;
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                };
                if should_spawn {
                    spawn_download_worker(Arc::clone(&state), id);
                }
            }
        }
        "cancel" => {
            if let Some(id) = payload.id {
                let mut file_to_clean = None;
                {
                    let mut jobs = state.downloads.lock().unwrap();
                    if let Some(pos) = jobs.iter().position(|j| j.view.id == id) {
                        jobs[pos].cancel.store(true, Ordering::SeqCst);
                        file_to_clean = Some(PathBuf::from(&jobs[pos].view.file_path));
                        jobs.remove(pos);
                    }
                }
                if let Some(p) = file_to_clean {
                    let part = p.with_extension(format!(
                        "{}.part",
                        p.extension().and_then(|e| e.to_str()).unwrap_or("mp4")
                    ));
                    let meta = p.with_extension(format!(
                        "{}.part.json",
                        p.extension().and_then(|e| e.to_str()).unwrap_or("mp4")
                    ));
                    let _ = tokio::fs::remove_file(part).await;
                    let _ = tokio::fs::remove_file(meta).await;
                }
            }
        }
        "clear" => {
            let mut jobs = state.downloads.lock().unwrap();
            jobs.retain(|j| j.view.status == "downloading");
        }
        _ => return HttpResponse::error(400, "Unsupported download action"),
    }

    api_downloads_list(&state)
}

#[derive(Deserialize)]
struct DownloadPlayReq {
    id: String,
    player: Option<String>,
}

async fn api_downloads_play(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let payload: DownloadPlayReq = match serde_json::from_slice(&req.body) {
        Ok(p) => p,
        Err(e) => return HttpResponse::error(400, format!("Invalid JSON: {e}")),
    };
    let job_info = {
        let jobs = state.downloads.lock().unwrap();
        jobs.iter()
            .find(|j| j.view.id == payload.id)
            .map(|j| (j.view.status.clone(), j.view.file_path.clone(), j.view.title.clone()))
    };
    let Some((status, file_path, title)) = job_info else {
        return HttpResponse::error(404, "Download job not found");
    };
    if status != "completed" {
        return HttpResponse::error(400, "Wait until the download completes to play it.");
    }
    if !Path::new(&file_path).is_file() {
        return HttpResponse::error(404, "Downloaded file is missing from storage.");
    }
    let cfg = state.config.lock().unwrap().clone();
    if is_android_client(payload.player.as_deref()) {
        let (mode, label) = resolve_android_player_mode(payload.player.as_deref(), &cfg);
        return HttpResponse::json(
            200,
            &serde_json::json!({
                "ok": true,
                "player": label,
                "playback_mode": mode,
                "stream_url": format!("file://{file_path}"),
                "headers": [],
                "subtitle_url": null,
                "title": title,
                "resumed_from_seconds": 0,
            }),
        );
    }
    match launch_or_resolve_playback(
        state,
        payload.player.as_deref(),
        &cfg,
        &file_path,
        &[],
        None,
        &title,
        None,
        None,
        None,
    )
    .await
    {
        Ok(resp) => HttpResponse::json(200, &resp),
        Err(msg) => HttpResponse::error(500, msg),
    }
}

fn api_library(state: &AppState) -> HttpResponse {
    let (continue_watching, history_list) = {
        let mut hist = state.history.lock().unwrap();
        hist.reconcile_pending_playback_states();
        let mut all = hist.recent.clone();
        all.sort_by_key(|i| std::cmp::Reverse(i.timestamp));
        let cw: Vec<WatchHistoryItem> = all.iter().filter(|i| i.is_in_progress()).cloned().collect();
        (cw, all)
    };
    let mut favs = state.favorites.lock().unwrap().items.clone();
    favs.sort_by_key(|f| std::cmp::Reverse(f.added_at));

    HttpResponse::json(
        200,
        &serde_json::json!({
            "ok": true,
            "continue_watching": continue_watching,
            "history": history_list,
            "favorites": favs,
        }),
    )
}

#[derive(Deserialize)]
struct ToggleFavReq {
    provider: String,
    subject_id: String,
    title: String,
    cover_url: Option<String>,
    stype: i64,
    release_year: Option<String>,
}

fn api_favorites_toggle(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let payload: ToggleFavReq = match serde_json::from_slice(&req.body) {
        Ok(p) => p,
        Err(e) => return HttpResponse::error(400, format!("Invalid JSON: {e}")),
    };
    let item = FavoriteItem {
        provider: payload.provider,
        subject_id: payload.subject_id,
        title: payload.title,
        cover_url: payload.cover_url,
        stype: payload.stype,
        release_year: payload.release_year.unwrap_or_default(),
        added_at: now_secs(),
    };
    let now_favorited = state.favorites.lock().unwrap().toggle(item);
    HttpResponse::json(
        200,
        &serde_json::json!({ "ok": true, "is_favorite": now_favorited }),
    )
}

#[derive(Deserialize)]
struct HistoryActionReq {
    action: String,
    provider: Option<String>,
    subject_id: Option<String>,
    season: Option<usize>,
    episode: Option<usize>,
}

fn api_history_action(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let payload: HistoryActionReq = match serde_json::from_slice(&req.body) {
        Ok(p) => p,
        Err(e) => return HttpResponse::error(400, format!("Invalid JSON: {e}")),
    };
    let mut hist = state.history.lock().unwrap();
    match payload.action.as_str() {
        "remove" => {
            if let (Some(p), Some(s)) = (payload.provider.as_deref(), payload.subject_id.as_deref()) {
                hist.remove(p, s, payload.season.unwrap_or(0), payload.episode.unwrap_or(0));
            }
        }
        "clear" => hist.clear(),
        _ => return HttpResponse::error(400, "Unknown history action"),
    }
    HttpResponse::json(200, &serde_json::json!({ "ok": true }))
}

#[derive(Deserialize)]
struct HistoryProgressReq {
    provider: String,
    subject_id: String,
    title: String,
    cover_url: Option<String>,
    release_year: Option<String>,
    is_series: Option<bool>,
    season: Option<usize>,
    episode: Option<usize>,
    progress_seconds: u64,
    duration_seconds: Option<u64>,
    completed: Option<bool>,
    stream_filename: Option<String>,
}

fn api_history_progress(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let payload: HistoryProgressReq = match serde_json::from_slice(&req.body) {
        Ok(p) => p,
        Err(e) => return HttpResponse::error(400, format!("Invalid JSON: {e}")),
    };
    if payload.subject_id.trim().is_empty() {
        return HttpResponse::json(200, &serde_json::json!({ "ok": true }));
    }
    let is_series = payload.is_series.unwrap_or(false);
    let dur = payload.duration_seconds.filter(|&d| d > 0);
    let completed = payload.completed.unwrap_or_else(|| {
        dur.is_some_and(|d| payload.progress_seconds >= (d as f64 * 0.90) as u64)
    });
    let item = WatchHistoryItem {
        provider: payload.provider,
        subject_id: payload.subject_id,
        title: payload.title,
        cover_url: payload.cover_url,
        stype: if is_series { 2 } else { 1 },
        release_year: payload.release_year.unwrap_or_default(),
        season: if is_series { payload.season.unwrap_or(1) } else { 0 },
        episode: if is_series { payload.episode.unwrap_or(1) } else { 0 },
        timestamp: now_secs(),
        duration_seconds: dur,
        progress_seconds: payload.progress_seconds,
        completed,
        stream_filename: payload.stream_filename,
    };
    {
        let mut hist = state.history.lock().unwrap();
        hist.update_progress(item, payload.progress_seconds, dur, completed);
    }
    HttpResponse::json(200, &serde_json::json!({ "ok": true }))
}

async fn reload_tv_channels(state: &AppState) -> Vec<Channel> {
    let playlists = state.tv_playlists.lock().unwrap().clone();
    let parser = Arc::new(M3UParser::new());
    let futs = playlists.into_iter().map(|src| {
        let p = Arc::clone(&parser);
        async move { p.fetch_playlist(&src).await.unwrap_or_default() }
    });
    let fetched = futures::future::join_all(futs).await;
    let mut all = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for channels in fetched {
        for ch in channels {
            if !ch.stream_url.is_empty() && seen.insert(ch.stream_url.clone()) {
                all.push(ch);
            }
        }
    }
    *state.tv_channels.lock().unwrap() = all.clone();
    all
}

async fn api_tv_channels(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let refresh = req.query.get("refresh").is_some_and(|v| v == "1" || v == "true");
    let channels = {
        let existing = state.tv_channels.lock().unwrap().clone();
        if existing.is_empty() || refresh {
            drop(existing);
            reload_tv_channels(state).await
        } else {
            existing
        }
    };
    let playlists = state.tv_playlists.lock().unwrap().clone();
    HttpResponse::json(
        200,
        &serde_json::json!({
            "ok": true,
            "playlists": playlists,
            "channels": channels,
        }),
    )
}

#[derive(Deserialize)]
struct TvPlaylistReq {
    action: String,
    source: Option<String>,
    index: Option<usize>,
}

async fn api_tv_playlists(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let payload: TvPlaylistReq = match serde_json::from_slice(&req.body) {
        Ok(p) => p,
        Err(e) => return HttpResponse::error(400, format!("Invalid JSON: {e}")),
    };

    {
        let mut playlists = state.tv_playlists.lock().unwrap();
        match payload.action.as_str() {
            "add" => {
                if let Some(src) = payload.source.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
                    if !playlists.contains(&src) {
                        playlists.push(src);
                        save_tv_playlists(&playlists);
                    }
                }
            }
            "remove" => {
                if let Some(idx) = payload.index {
                    if idx < playlists.len() {
                        playlists.remove(idx);
                        save_tv_playlists(&playlists);
                    }
                }
            }
            "reload" => {}
            _ => return HttpResponse::error(400, "Unknown TV playlist action"),
        }
    }

    let channels = reload_tv_channels(state).await;
    let playlists = state.tv_playlists.lock().unwrap().clone();
    HttpResponse::json(
        200,
        &serde_json::json!({
            "ok": true,
            "playlists": playlists,
            "channels": channels,
        }),
    )
}

#[derive(Deserialize)]
struct TvPlayReq {
    stream_url: String,
    title: Option<String>,
    player: Option<String>,
}

async fn api_tv_play(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let payload: TvPlayReq = match serde_json::from_slice(&req.body) {
        Ok(p) => p,
        Err(e) => return HttpResponse::error(400, format!("Invalid JSON: {e}")),
    };
    if !net::is_http_url(&payload.stream_url) {
        return HttpResponse::error(400, "Invalid stream URL");
    }
    let cfg = state.config.lock().unwrap().clone();
    if !is_android_client(payload.player.as_deref()) {
        if let Err(msg) = select_player(payload.player.as_deref(), &cfg, &[]) {
            return HttpResponse::error(400, msg);
        }
    }
    let title = clean_opt(payload.title).unwrap_or_else(|| "Live TV".to_string());
    match launch_or_resolve_playback(
        state,
        payload.player.as_deref(),
        &cfg,
        &payload.stream_url,
        &[],
        None,
        &title,
        None,
        None,
        None,
    )
    .await
    {
        Ok(resp) => HttpResponse::json(200, &resp),
        Err(err) => HttpResponse::error(500, err),
    }
}

fn api_custom_streams_get(state: &AppState) -> HttpResponse {
    let streams = state.custom_streams.lock().unwrap().clone();
    HttpResponse::json(200, &serde_json::json!({ "ok": true, "streams": streams }))
}

#[derive(Deserialize)]
struct CustomStreamActionReq {
    action: String,
    id: Option<String>,
    title: Option<String>,
    url: Option<String>,
    category: Option<String>,
    subtitle_url: Option<String>,
    referer: Option<String>,
    user_agent: Option<String>,
}

fn clean_opt(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn api_custom_streams_post(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let payload: CustomStreamActionReq = match serde_json::from_slice(&req.body) {
        Ok(p) => p,
        Err(e) => return HttpResponse::error(400, format!("Invalid JSON: {e}")),
    };

    let mut streams = state.custom_streams.lock().unwrap();
    match payload.action.as_str() {
        "add" => {
            let Some(url) = clean_opt(payload.url) else {
                return HttpResponse::error(400, "Stream URL is required.");
            };
            if !net::is_http_url(&url) {
                return HttpResponse::error(400, "Only http:// or https:// stream URLs are supported.");
            }
            let sub = clean_opt(payload.subtitle_url);
            if let Some(ref s) = sub {
                if !net::is_http_url(s) {
                    return HttpResponse::error(400, "Subtitle URL must be http:// or https://.");
                }
            }
            let title = clean_opt(payload.title).unwrap_or_else(|| "Custom Stream".to_string());
            let category = clean_opt(payload.category).unwrap_or_else(default_custom_category);
            let ts = now_secs();
            let id = format!("cs_{}_{}", ts, &cache::md5_hex(&format!("{title}:{url}:{ts}"))[..8]);
            streams.insert(
                0,
                CustomStream {
                    id,
                    title,
                    url,
                    category,
                    subtitle_url: sub,
                    referer: clean_opt(payload.referer),
                    user_agent: clean_opt(payload.user_agent),
                    created_at: ts,
                },
            );
            save_custom_streams(&streams);
        }
        "update" => {
            let Some(id) = clean_opt(payload.id) else {
                return HttpResponse::error(400, "Missing stream id.");
            };
            let Some(url) = clean_opt(payload.url) else {
                return HttpResponse::error(400, "Stream URL is required.");
            };
            if !net::is_http_url(&url) {
                return HttpResponse::error(400, "Only http:// or https:// stream URLs are supported.");
            }
            let sub = clean_opt(payload.subtitle_url);
            if let Some(ref s) = sub {
                if !net::is_http_url(s) {
                    return HttpResponse::error(400, "Subtitle URL must be http:// or https://.");
                }
            }
            let Some(item) = streams.iter_mut().find(|s| s.id == id) else {
                return HttpResponse::error(404, "Custom stream not found.");
            };
            if let Some(t) = clean_opt(payload.title) {
                item.title = t;
            }
            item.url = url;
            if let Some(c) = clean_opt(payload.category) {
                item.category = c;
            }
            item.subtitle_url = sub;
            item.referer = clean_opt(payload.referer);
            item.user_agent = clean_opt(payload.user_agent);
            save_custom_streams(&streams);
        }
        "remove" => {
            if let Some(id) = clean_opt(payload.id) {
                streams.retain(|s| s.id != id);
                save_custom_streams(&streams);
            }
        }
        _ => return HttpResponse::error(400, "Unknown custom stream action"),
    }

    HttpResponse::json(200, &serde_json::json!({ "ok": true, "streams": *streams }))
}

#[derive(Deserialize)]
struct CustomStreamLaunchReq {
    url: String,
    title: Option<String>,
    subtitle_url: Option<String>,
    referer: Option<String>,
    user_agent: Option<String>,
    player: Option<String>,
}

fn build_custom_headers(referer: Option<String>, user_agent: Option<String>) -> Vec<(String, String)> {
    let mut headers = Vec::new();
    if let Some(r) = clean_opt(referer) {
        headers.push(("Referer".to_string(), r));
    }
    if let Some(ua) = clean_opt(user_agent) {
        headers.push(("User-Agent".to_string(), ua));
    }
    headers
}

async fn api_custom_streams_play(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let payload: CustomStreamLaunchReq = match serde_json::from_slice(&req.body) {
        Ok(p) => p,
        Err(e) => return HttpResponse::error(400, format!("Invalid JSON: {e}")),
    };
    let url = payload.url.trim().to_string();
    if !net::is_http_url(&url) {
        return HttpResponse::error(400, "Stream URL must start with http:// or https://");
    }
    let headers = build_custom_headers(payload.referer, payload.user_agent);
    let cfg = state.config.lock().unwrap().clone();
    if !is_android_client(payload.player.as_deref()) {
        if let Err(msg) = select_player(payload.player.as_deref(), &cfg, &headers) {
            return HttpResponse::error(400, msg);
        }
    }
    let title = clean_opt(payload.title).unwrap_or_else(|| "Custom Stream".to_string());
    match launch_or_resolve_playback(
        state,
        payload.player.as_deref(),
        &cfg,
        &url,
        &headers,
        payload.subtitle_url,
        &title,
        None,
        None,
        None,
    )
    .await
    {
        Ok(resp) => HttpResponse::json(200, &resp),
        Err(err) => HttpResponse::error(500, err),
    }
}

fn api_custom_streams_download(req: &HttpRequest, state: Arc<AppState>) -> HttpResponse {
    let payload: CustomStreamLaunchReq = match serde_json::from_slice(&req.body) {
        Ok(p) => p,
        Err(e) => return HttpResponse::error(400, format!("Invalid JSON: {e}")),
    };
    let url = payload.url.trim().to_string();
    let headers = build_custom_headers(payload.referer, payload.user_agent);
    let title = clean_opt(payload.title).unwrap_or_else(|| "Custom_Stream".to_string());
    match enqueue_download_job(state, &title, false, 0, 0, url, headers, None, payload.subtitle_url) {
        Ok(view) => HttpResponse::json(200, &serde_json::json!({ "ok": true, "job": view })),
        Err(msg) => HttpResponse::error(400, msg),
    }
}

fn lookup_library_state(
    state: &AppState,
    provider_key: &str,
    subject_id: &str,
    title: &str,
    is_series: bool,
    year_str: &str,
) -> (bool, Option<WatchHistoryItem>, Vec<String>) {
    let stype = if is_series { 2 } else { 1 };
    let is_favorite = {
        let favs = state.favorites.lock().unwrap();
        let ident = crate::models::SubjectIdentity {
            provider: provider_key,
            subject_id,
            title,
            stype,
            release_year: year_str,
        };
        favs.is_favorite(&ident)
    };

    let (history_item, watched_episodes) = {
        let mut hist = state.history.lock().unwrap();
        hist.reconcile_pending_playback_states();
        let mut latest: Option<WatchHistoryItem> = None;
        let mut watched = Vec::<String>::new();
        for item in &hist.recent {
            if item.subject_id == subject_id
                || (!title.is_empty()
                    && clean_moviebox_title(&item.title)
                        .eq_ignore_ascii_case(clean_moviebox_title(title)))
            {
                if item.completed && item.season > 0 && item.episode > 0 {
                    watched.push(format!("{}:{}", item.season, item.episode));
                }
                if latest.as_ref().is_none_or(|cur| item.timestamp >= cur.timestamp) {
                    latest = Some(item.clone());
                }
            }
        }
        (latest, watched)
    };

    (is_favorite, history_item, watched_episodes)
}

fn prepare_history_and_resume(
    state: &AppState,
    provider_key: &str,
    subject_id: &str,
    title: &str,
    cover_url: Option<String>,
    release_year: &str,
    is_series: bool,
    season: usize,
    episode: usize,
    duration_seconds: Option<u64>,
    stream_filename: Option<String>,
) -> (Option<WatchHistoryItem>, Option<u64>) {
    let history_item = if !subject_id.is_empty() {
        Some(WatchHistoryItem {
            provider: provider_key.to_string(),
            subject_id: subject_id.to_string(),
            title: title.to_string(),
            cover_url,
            stype: if is_series { 2 } else { 1 },
            release_year: release_year.to_string(),
            season,
            episode,
            timestamp: now_secs(),
            duration_seconds,
            progress_seconds: 0,
            completed: false,
            stream_filename,
        })
    } else {
        None
    };

    let resume_seconds = if let Some(item) = &history_item {
        let mut hist = state.history.lock().unwrap();
        let res = hist
            .get_item(&item.provider, &item.subject_id, item.season, item.episode, Some(&item.title))
            .filter(|existing| existing.is_in_progress())
            .map(|existing| existing.progress_seconds);
        hist.record_start(item, res.unwrap_or(0));
        res
    } else {
        None
    };

    (history_item, resume_seconds)
}

async fn api_anime_home(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let category = req
        .query
        .get("category")
        .map(|s| s.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("hindi");
    let page: usize = req
        .query
        .get("page")
        .and_then(|s| s.parse().ok())
        .unwrap_or(1)
        .max(1);

    match state.anime_client.browse(category, page).await {
        Ok(res) => HttpResponse::json(
            200,
            &serde_json::json!({
                "ok": true,
                "provider": "animeworld",
                "category": res.category,
                "page": res.page,
                "sections": res.sections,
                "items": res.items,
                "has_next": res.has_next,
            }),
        ),
        Err(msg) => HttpResponse::error(502, msg),
    }
}

async fn api_anime_search(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let Some(q) = req.query.get("q").filter(|s| !s.trim().is_empty()) else {
        return HttpResponse::error(400, "Missing search query q");
    };
    let page: usize = req
        .query
        .get("page")
        .and_then(|s| s.parse().ok())
        .unwrap_or(1)
        .max(1);

    match state.anime_client.search(q, page).await {
        Ok(res) => HttpResponse::json(
            200,
            &serde_json::json!({
                "ok": true,
                "provider": "animeworld",
                "query": q,
                "page": res.page,
                "items": res.items,
                "has_next": res.has_next,
            }),
        ),
        Err(msg) => HttpResponse::error(502, msg),
    }
}

async fn api_anime_details(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let Some(id) = req.query.get("id").filter(|s| !s.trim().is_empty()) else {
        return HttpResponse::error(400, "Missing AnimeWorld id");
    };

    let details = match state.anime_client.details(id).await {
        Ok(d) => d,
        Err(msg) => return HttpResponse::error(502, msg),
    };

    let year_str = details.year.clone().unwrap_or_default();
    let (is_favorite, history_item, watched_episodes) = lookup_library_state(
        state,
        "animeworld",
        &details.id,
        &details.title,
        details.is_series,
        &year_str,
    );

    HttpResponse::json(
        200,
        &serde_json::json!({
            "ok": true,
            "details": details,
            "is_favorite": is_favorite,
            "history_item": history_item,
            "watched_episodes": watched_episodes,
        }),
    )
}

async fn api_anime_streams(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let ep = req
        .query
        .get("episode_url")
        .or_else(|| req.query.get("id"))
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());
    let Some(episode_url) = ep else {
        return HttpResponse::error(400, "Missing episode_url");
    };

    match state.anime_client.streams(episode_url).await {
        Ok(streams) => HttpResponse::json(200, &serde_json::json!({ "ok": true, "streams": streams })),
        Err(msg) => HttpResponse::error(502, msg),
    }
}

#[derive(Deserialize)]
struct AnimeLaunchReq {
    subject_id: Option<String>,
    title: Option<String>,
    cover_url: Option<String>,
    release_year: Option<String>,
    duration: Option<String>,
    is_series: Option<bool>,
    season: Option<usize>,
    episode: Option<usize>,
    episode_url: String,
    server: Option<String>,
    lang_code: Option<String>,
    part_index: Option<usize>,
    stream_url: Option<String>,
    referer: Option<String>,
    stream_label: Option<String>,
    player: Option<String>,
}

async fn resolve_anime_launch_target(
    state: &AppState,
    payload: &AnimeLaunchReq,
) -> Result<(String, String, String), String> {
    if let Some(srv) = payload.server.as_deref().filter(|s| !s.trim().is_empty()) {
        if animeworld::is_allowed_site_url(&payload.episode_url) {
            match state
                .anime_client
                .resolve_fresh_stream(
                    &payload.episode_url,
                    srv,
                    payload.lang_code.as_deref(),
                    payload.part_index,
                )
                .await
            {
                Ok(opt) => return Ok((opt.url, opt.referer, opt.stream_type)),
                Err(err) => {
                    log::warn!("fresh anime stream lookup failed ({err}); checking fallback url");
                }
            }
        }
    }

    let fallback = payload
        .stream_url
        .as_deref()
        .map(str::trim)
        .filter(|s| net::is_http_url(s))
        .ok_or_else(|| "Unable to resolve a playable AnimeWorld stream URL.".to_string())?;
    let referer = payload
        .referer
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(animeworld::NEKOMUX_REFERER);
    let kind = if fallback.to_ascii_lowercase().contains(".m3u8") {
        "hls"
    } else {
        "mp4"
    };
    Ok((fallback.to_string(), referer.to_string(), kind.to_string()))
}

async fn api_anime_play(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let payload: AnimeLaunchReq = match serde_json::from_slice(&req.body) {
        Ok(p) => p,
        Err(e) => return HttpResponse::error(400, format!("Invalid JSON: {e}")),
    };

    let (stream_url, referer, _) = match resolve_anime_launch_target(state, &payload).await {
        Ok(v) => v,
        Err(msg) => return HttpResponse::error(502, msg),
    };

    let headers = vec![
        ("Referer".to_string(), referer),
        ("User-Agent".to_string(), net::DEFAULT_BROWSER_USER_AGENT.to_string()),
    ];
    let cfg = state.config.lock().unwrap().clone();
    if !is_android_client(payload.player.as_deref()) {
        if let Err(msg) = select_player(payload.player.as_deref(), &cfg, &headers) {
            return HttpResponse::error(400, msg);
        }
    }

    let title = clean_opt(payload.title.clone()).unwrap_or_else(|| "Anime Episode".to_string());
    let subject_id = clean_opt(payload.subject_id.clone())
        .unwrap_or_else(|| animeworld::make_url_subject_id(&payload.episode_url));
    let is_series = payload.is_series.unwrap_or(true);
    let season = if is_series { payload.season.unwrap_or(1) } else { 0 };
    let episode = if is_series { payload.episode.unwrap_or(1) } else { 0 };
    let duration_seconds = payload.duration.as_deref().and_then(parse_duration_seconds);

    let (history_item, resume_seconds) = prepare_history_and_resume(
        state,
        "animeworld",
        &subject_id,
        &title,
        payload.cover_url.clone(),
        payload.release_year.as_deref().unwrap_or_default(),
        is_series,
        season,
        episode,
        duration_seconds,
        payload.stream_label.clone(),
    );

    let preferred_name = if season > 0 || episode > 0 {
        format!("{title} - S{season:02}E{episode:02}")
    } else {
        title
    };

    match launch_or_resolve_playback(
        state,
        payload.player.as_deref(),
        &cfg,
        &stream_url,
        &headers,
        None,
        &preferred_name,
        resume_seconds,
        None,
        history_item,
    )
    .await
    {
        Ok(resp) => HttpResponse::json(200, &resp),
        Err(err) => HttpResponse::error(500, err),
    }
}

async fn api_anime_download(req: &HttpRequest, state: Arc<AppState>) -> HttpResponse {
    let payload: AnimeLaunchReq = match serde_json::from_slice(&req.body) {
        Ok(p) => p,
        Err(e) => return HttpResponse::error(400, format!("Invalid JSON: {e}")),
    };

    let (stream_url, referer, stream_kind) = match resolve_anime_launch_target(&state, &payload).await {
        Ok(v) => v,
        Err(msg) => return HttpResponse::error(502, msg),
    };

    if stream_kind == "hls" || stream_url.to_ascii_lowercase().contains(".m3u8") {
        return HttpResponse::error(
            400,
            "HLS (.m3u8) streams cannot be saved directly as MP4; pick an MP4 language option instead.",
        );
    }

    let headers = vec![
        ("Referer".to_string(), referer),
        ("User-Agent".to_string(), net::DEFAULT_BROWSER_USER_AGENT.to_string()),
    ];
    let title = clean_opt(payload.title).unwrap_or_else(|| "Anime Episode".to_string());
    let is_series = payload.is_series.unwrap_or(true);
    let season = if is_series { payload.season.unwrap_or(1) } else { 0 };
    let episode = if is_series { payload.episode.unwrap_or(1) } else { 0 };

    match enqueue_download_job(state, &title, is_series, season, episode, stream_url, headers, None, None) {
        Ok(view) => HttpResponse::json(200, &serde_json::json!({ "ok": true, "job": view })),
        Err(msg) => HttpResponse::error(400, msg),
    }
}

async fn api_fullmovies_home(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let category = req
        .query
        .get("category")
        .map(|s| s.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("movies");
    let page: usize = req
        .query
        .get("page")
        .and_then(|s| s.parse().ok())
        .unwrap_or(1)
        .max(1);

    match state.service.browse_fourk(category, page).await {
        Ok(items) => {
            let serialized: Vec<serde_json::Value> = items
                .into_iter()
                .map(|item| {
                    serde_json::json!({
                        "id": item.id.value,
                        "provider": item.id.provider.cache_key(),
                        "title": item.title,
                        "media_type": item.media_type,
                        "year": item.year,
                        "poster_url": item.poster_url,
                        "season_count": item.season_count,
                    })
                })
                .collect();
            let has_next = !serialized.is_empty();
            HttpResponse::json(
                200,
                &serde_json::json!({
                    "ok": true,
                    "provider": "fourkhdhub",
                    "category": category,
                    "page": page,
                    "has_next": has_next,
                    "items": serialized,
                }),
            )
        }
        Err(err) => HttpResponse::error(502, err.user_message(ProviderKind::FourKHdHub)),
    }
}

fn api_settings_get(state: &AppState) -> HttpResponse {
    let cfg = state.config.lock().unwrap().clone();
    let addons = state.addons.lock().unwrap().clone();
    let effective_download_dir = service::resolve_download_dir(cfg.download_dir.as_deref().map(Path::new));
    HttpResponse::json(
        200,
        &serde_json::json!({
            "ok": true,
            "config": cfg,
            "effective_download_dir": effective_download_dir.to_string_lossy(),
            "players": available_players_json(),
            "addons": addons,
        }),
    )
}

#[derive(Deserialize)]
struct SettingsUpdateReq {
    default_player: Option<Option<String>>,
    download_dir: Option<Option<String>>,
    active_provider: Option<ProviderKind>,
    fourkhdhub_enabled: Option<bool>,
    dramachi_enabled: Option<bool>,
    bdix_circleftp_enabled: Option<bool>,
    bdix_dhakaflix_enabled: Option<bool>,
    addons_enabled: Option<bool>,
}

fn api_settings_post(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let payload: SettingsUpdateReq = match serde_json::from_slice(&req.body) {
        Ok(p) => p,
        Err(e) => return HttpResponse::error(400, format!("Invalid JSON: {e}")),
    };
    {
        let mut cfg = state.config.lock().unwrap();
        if let Some(p) = payload.default_player {
            cfg.default_player = p.filter(|s| !s.trim().is_empty() && !s.eq_ignore_ascii_case("auto"));
        }
        if let Some(d) = payload.download_dir {
            cfg.download_dir = d.filter(|s| !s.trim().is_empty());
        }
        if let Some(ap) = payload.active_provider {
            cfg.active_provider = ap;
        }
        if let Some(v) = payload.fourkhdhub_enabled {
            cfg.fourkhdhub_enabled = v;
        }
        if let Some(v) = payload.dramachi_enabled {
            cfg.dramachi_enabled = v;
        }
        if let Some(v) = payload.bdix_circleftp_enabled {
            cfg.bdix_circleftp_enabled = v;
        }
        if let Some(v) = payload.bdix_dhakaflix_enabled {
            cfg.bdix_dhakaflix_enabled = v;
        }
        if let Some(v) = payload.addons_enabled {
            cfg.addons_enabled = v;
        }
        config::save(&cfg);
    }
    api_settings_get(state)
}

#[derive(Deserialize)]
struct AddonActionReq {
    action: String,
    url: Option<String>,
    index: Option<usize>,
}

async fn api_addons_post(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let payload: AddonActionReq = match serde_json::from_slice(&req.body) {
        Ok(p) => p,
        Err(e) => return HttpResponse::error(400, format!("Invalid JSON: {e}")),
    };

    match payload.action.as_str() {
        "install" => {
            let Some(raw_url) = payload.url.filter(|s| !s.trim().is_empty()) else {
                return HttpResponse::error(400, "Missing manifest URL");
            };
            let normalized = AddonClient::normalize_manifest_url(&raw_url);
            let manifest = match state.service.fetch_addon_manifest(&normalized).await {
                Ok(m) => m,
                Err(e) => return HttpResponse::error(502, e),
            };
            let mut addons = state.addons.lock().unwrap();
            if addons.iter().any(|a| a.manifest_url == normalized) {
                return HttpResponse::error(400, "Addon already installed");
            }
            addons.push(InstalledAddon::from_manifest(normalized, &manifest));
            config::save_addons(&addons);
        }
        "toggle" => {
            if let Some(idx) = payload.index {
                let mut addons = state.addons.lock().unwrap();
                if idx < addons.len() && !addons[idx].is_core() {
                    addons[idx].enabled = !addons[idx].enabled;
                    config::save_addons(&addons);
                }
            }
        }
        "remove" => {
            if let Some(idx) = payload.index {
                let mut addons = state.addons.lock().unwrap();
                if idx < addons.len() && !addons[idx].is_core() {
                    addons.remove(idx);
                    config::save_addons(&addons);
                }
            }
        }
        _ => return HttpResponse::error(400, "Unknown addon action"),
    }

    let addons = state.addons.lock().unwrap().clone();
    HttpResponse::json(200, &serde_json::json!({ "ok": true, "addons": addons }))
}

async fn api_cache_clear() -> HttpResponse {
    match tokio::task::spawn_blocking(cache::clear_all_cache).await {
        Ok(Ok(())) => HttpResponse::json(200, &serde_json::json!({ "ok": true })),
        Ok(Err(e)) => HttpResponse::error(500, e),
        Err(e) => HttpResponse::error(500, e.to_string()),
    }
}

#[derive(Deserialize)]
struct OpenFolderReq {
    path: Option<String>,
}

fn api_open_folder(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let payload: OpenFolderReq = serde_json::from_slice(&req.body).unwrap_or(OpenFolderReq { path: None });
    let target = match payload.path.filter(|s| !s.trim().is_empty()) {
        Some(p) => PathBuf::from(p),
        None => {
            let cfg_dir = state.config.lock().unwrap().download_dir.clone();
            let dir = service::resolve_download_dir(cfg_dir.as_deref().map(Path::new));
            let _ = std::fs::create_dir_all(&dir);
            dir
        }
    };
    let folder = if target.is_file() {
        target.parent().unwrap_or(&target).to_path_buf()
    } else {
        target
    };
    let _ = std::fs::create_dir_all(&folder);
    if is_android_runtime() {
        return HttpResponse::json(
            200,
            &serde_json::json!({
                "ok": true,
                "path": folder.to_string_lossy(),
                "message": format!("Downloads saved to {}", folder.display()),
            }),
        );
    }
    match std::process::Command::new("explorer.exe").arg(&folder).spawn() {
        Ok(_) => HttpResponse::json(200, &serde_json::json!({ "ok": true })),
        Err(e) => HttpResponse::error(500, format!("Failed to open Explorer: {e}")),
    }
}

#[derive(Deserialize)]
struct OpenUrlReq {
    url: String,
}

fn api_open_url(req: &HttpRequest) -> HttpResponse {
    let payload: OpenUrlReq = match serde_json::from_slice(&req.body) {
        Ok(p) => p,
        Err(e) => return HttpResponse::error(400, format!("Invalid JSON: {e}")),
    };
    let parsed = match reqwest::Url::parse(payload.url.trim()) {
        Ok(u) => u,
        Err(e) => return HttpResponse::error(400, format!("Invalid URL: {e}")),
    };
    let allowed = parsed.scheme() == "https"
        && matches!(
            parsed.host_str().map(|h| h.to_ascii_lowercase()).as_deref(),
            Some("hdplay4u.net")
                | Some("www.hdplay4u.net")
                | Some("helloanime.in")
                | Some("www.helloanime.in")
        );
    if !allowed {
        return HttpResponse::error(400, "Only https://hdplay4u.net or https://helloanime.in URLs are permitted.");
    }
    match open::that_detached(parsed.as_str()) {
        Ok(()) => HttpResponse::json(
            200,
            &serde_json::json!({ "ok": true, "url": parsed.as_str() }),
        ),
        Err(e) => HttpResponse::error(500, format!("Failed to open browser: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn test_start_embedded_server_blocking_runs_outside_tokio() {
        let dir = tempfile::tempdir().expect("temp dir");
        let ui_dir = dir.path().join("ui");
        std::fs::create_dir_all(&ui_dir).expect("ui dir");
        std::fs::write(ui_dir.join("index.html"), "<html>ok</html>").expect("index.html");

        let paths = config::AndroidPaths {
            config_dir: dir.path().join("config"),
            data_dir: dir.path().join("data"),
            cache_dir: dir.path().join("cache"),
            download_dir: dir.path().join("downloads"),
            is_tv: false,
        };

        let url = start_embedded_server_blocking(ui_dir, paths)
            .expect("embedded server should start outside an existing tokio runtime");
        assert!(url.starts_with("http://127.0.0.1:"));

        let addr = url.trim_start_matches("http://");
        let mut stream = std::net::TcpStream::connect(addr).expect("connect health endpoint");
        stream
            .write_all(b"GET /api/health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
            .expect("write request");
        let mut buf = String::new();
        stream.read_to_string(&mut buf).expect("read response");
        assert!(buf.contains("200 OK"), "unexpected response: {buf}");
        assert!(buf.contains("\"ok\":true"), "missing ok=true in {buf}");
    }
}
