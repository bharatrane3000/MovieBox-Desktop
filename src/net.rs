use std::net::SocketAddr;
use std::sync::Arc;

use hickory_resolver::TokioResolver;
use hickory_resolver::config::{LookupIpStrategy, NameServerConfig, ResolverConfig};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};

pub const DEFAULT_BROWSER_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";
pub const APP_HTTP_USER_AGENT: &str = concat!("MovieBox-Tui/", env!("CARGO_PKG_VERSION"));

static GLOBAL_RESOLVER: std::sync::LazyLock<Arc<TokioResolver>> =
    std::sync::LazyLock::new(|| Arc::new(build_resolver()));

static FALLBACK_RESOLVER: std::sync::LazyLock<Arc<TokioResolver>> =
    std::sync::LazyLock::new(|| Arc::new(build_fallback_resolver()));

fn build_fallback_resolver() -> TokioResolver {
    let mut builder = TokioResolver::builder_with_config(fallback_config(), Default::default());
    builder.options_mut().ip_strategy = LookupIpStrategy::Ipv4AndIpv6;
    builder.build().expect("fallback resolver build")
}

#[derive(Debug, Default, Clone)]
pub struct FallbackResolver;

impl FallbackResolver {
    pub fn new() -> Self {
        Self
    }
}

fn fallback_config() -> ResolverConfig {
    let servers: Vec<NameServerConfig> = [
        "1.1.1.1",
        "1.0.0.1",
        "8.8.8.8",
        "8.8.4.4",
        "9.9.9.9",
        "149.112.112.112",
    ]
    .into_iter()
    .filter_map(|s| s.parse::<std::net::IpAddr>().ok())
    .map(NameServerConfig::udp_and_tcp)
    .collect();
    ResolverConfig::from_name_servers(servers)
}

fn build_resolver() -> TokioResolver {
    let mut builder = if cfg!(target_os = "android") {
        TokioResolver::builder_with_config(fallback_config(), Default::default())
    } else {
        match TokioResolver::builder_tokio() {
            Ok(builder) => builder,
            Err(e) => {
                log::warn!(
                    "system DNS resolver failed ({e}); falling back to public DNS (Cloudflare/Google/Quad9)"
                );
                TokioResolver::builder_with_config(fallback_config(), Default::default())
            }
        }
    };
    builder.options_mut().ip_strategy = LookupIpStrategy::Ipv4AndIpv6;
    builder.build().expect("resolver build")
}

fn is_non_public_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_multicast()
        }
        std::net::IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unique_local()
                || v6.is_unicast_link_local()
                || v6.is_unspecified()
                || v6.is_multicast()
                || v6
                    .to_ipv4_mapped()
                    .is_some_and(|v4| is_non_public_ip(std::net::IpAddr::V4(v4)))
        }
    }
}

fn name_allows_non_public(name: &str) -> bool {
    let name = name.trim_end_matches('.');
    if let Ok(ip) = name.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(v4) => v4.is_loopback() || v4.is_private(),
            std::net::IpAddr::V6(v6) => {
                v6.is_loopback()
                    || v6.is_unique_local()
                    || v6
                        .to_ipv4_mapped()
                        .is_some_and(|v4| v4.is_loopback() || v4.is_private())
            }
        };
    }
    let lower = name.trim_end_matches('.').to_ascii_lowercase();
    lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
        || lower.ends_with(".internal")
        || lower.ends_with(".lan")
        || lower.ends_with(".home")
}

fn filter_public_addrs(name: &str, addrs: Vec<SocketAddr>) -> Vec<SocketAddr> {
    if name_allows_non_public(name) {
        return addrs;
    }
    addrs
        .into_iter()
        .filter(|a| !is_non_public_ip(a.ip()))
        .collect()
}

const DNS_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(300);
const DNS_CACHE_MAX_ENTRIES: usize = 512;
const DOH_CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);
const DOH_QUERY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);
const OS_DNS_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(2200);

const DOH_PRIMARY_ENDPOINTS: &[&str] = &[
    "https://1.1.1.1/dns-query",
    "https://8.8.8.8/resolve",
];

const DOH_SECONDARY_ENDPOINTS: &[&str] = &[
    "https://1.0.0.1/dns-query",
    "https://[2606:4700:4700::1111]/dns-query",
    "https://[2001:4860:4860::8888]/resolve",
];

type DnsCacheMap =
    std::collections::HashMap<String, (std::time::Instant, Vec<SocketAddr>)>;

static DNS_CACHE: std::sync::LazyLock<std::sync::Mutex<DnsCacheMap>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

static DOH_CLIENT: std::sync::LazyLock<Option<reqwest::Client>> =
    std::sync::LazyLock::new(|| {
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(DOH_CONNECT_TIMEOUT)
            .timeout(DOH_QUERY_TIMEOUT)
            .user_agent(APP_HTTP_USER_AGENT)
            .build()
            .ok()
    });

fn dns_cache_key(host: &str) -> String {
    host.trim().trim_end_matches('.').to_ascii_lowercase()
}

fn cache_get_dns(host: &str) -> Option<Vec<SocketAddr>> {
    let key = dns_cache_key(host);
    let mut cache = DNS_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let now = std::time::Instant::now();
    if let Some((expires_at, addrs)) = cache.get(&key) {
        if *expires_at > now && !addrs.is_empty() {
            return Some(addrs.clone());
        }
    }
    cache.remove(&key);
    None
}

fn cache_put_dns(host: &str, addrs: &[SocketAddr]) {
    if addrs.is_empty() {
        return;
    }
    let key = dns_cache_key(host);
    let mut cache = DNS_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let now = std::time::Instant::now();
    if cache.len() >= DNS_CACHE_MAX_ENTRIES {
        cache.retain(|_, (expires_at, _)| *expires_at > now);
        if cache.len() >= DNS_CACHE_MAX_ENTRIES {
            cache.clear();
        }
    }
    cache.insert(key, (now + DNS_CACHE_TTL, addrs.to_vec()));
}

fn is_valid_dns_query_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_'))
}

pub(crate) fn parse_doh_json_ips(body: &[u8]) -> Vec<std::net::IpAddr> {
    let Ok(val) = serde_json::from_slice::<serde_json::Value>(body) else {
        return Vec::new();
    };
    if let Some(status) = val.get("Status").and_then(|s| s.as_u64())
        && status != 0
    {
        return Vec::new();
    }
    let Some(answers) = val.get("Answer").and_then(|a| a.as_array()) else {
        return Vec::new();
    };
    let mut ips = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for entry in answers {
        let Some(rr_type) = entry.get("type").and_then(|t| t.as_u64()) else {
            continue;
        };
        if rr_type != 1 && rr_type != 28 {
            continue;
        }
        let Some(data) = entry.get("data").and_then(|d| d.as_str()) else {
            continue;
        };
        if let Ok(ip) = data.trim().parse::<std::net::IpAddr>()
            && seen.insert(ip)
        {
            ips.push(ip);
        }
    }
    ips
}

async fn query_doh_endpoint(
    client: &reqwest::Client,
    base_url: &str,
    host: &str,
    record_type: &str,
) -> Vec<std::net::IpAddr> {
    let url = format!("{base_url}?name={host}&type={record_type}");
    let Ok(resp) = client
        .get(&url)
        .header("Accept", "application/dns-json")
        .send()
        .await
    else {
        return Vec::new();
    };
    if !resp.status().is_success() {
        return Vec::new();
    }
    let Ok(bytes) = read_capped(resp, 64 * 1024).await else {
        return Vec::new();
    };
    parse_doh_json_ips(&bytes)
}

async fn query_doh_provider(
    client: &reqwest::Client,
    base_url: &str,
    host: &str,
) -> Vec<std::net::IpAddr> {
    let (v4, v6) = futures::future::join(
        query_doh_endpoint(client, base_url, host, "A"),
        query_doh_endpoint(client, base_url, host, "AAAA"),
    )
    .await;
    let mut merged = Vec::with_capacity(v4.len() + v6.len());
    let mut seen = std::collections::HashSet::new();
    for ip in v4.into_iter().chain(v6.into_iter()) {
        if seen.insert(ip) {
            merged.push(ip);
        }
    }
    merged
}

async fn race_doh_providers(
    client: &reqwest::Client,
    endpoints: &[&str],
    host: &str,
    raw_host: &str,
) -> (Vec<SocketAddr>, bool) {
    let mut pending: Vec<_> = endpoints
        .iter()
        .map(|endpoint| Box::pin(query_doh_provider(client, endpoint, host)))
        .collect();
    let mut saw_non_public = false;
    while !pending.is_empty() {
        let (ips, _idx, rest) = futures::future::select_all(pending).await;
        pending = rest;
        if ips.is_empty() {
            continue;
        }
        let raw: Vec<SocketAddr> = ips.into_iter().map(|ip| SocketAddr::new(ip, 0)).collect();
        let filtered = filter_public_addrs(raw_host, raw);
        if !filtered.is_empty() {
            return (filtered, saw_non_public);
        }
        saw_non_public = true;
    }
    (Vec::new(), saw_non_public)
}

async fn resolve_via_doh(host: &str) -> (Vec<SocketAddr>, bool) {
    let clean = host.trim().trim_end_matches('.');
    if !is_valid_dns_query_host(clean) {
        return (Vec::new(), false);
    }
    let Some(client) = DOH_CLIENT.as_ref() else {
        return (Vec::new(), false);
    };
    let (primary, saw_a) = race_doh_providers(client, DOH_PRIMARY_ENDPOINTS, clean, host).await;
    if !primary.is_empty() {
        return (primary, saw_a);
    }
    let (secondary, saw_b) =
        race_doh_providers(client, DOH_SECONDARY_ENDPOINTS, clean, host).await;
    (secondary, saw_a || saw_b)
}

async fn resolve_via_os(host: &str) -> (Vec<SocketAddr>, bool) {
    let clean = host.trim().trim_end_matches('.');
    let Ok(Ok(iter)) =
        tokio::time::timeout(OS_DNS_TIMEOUT, tokio::net::lookup_host((clean, 0))).await
    else {
        return (Vec::new(), false);
    };
    let mut seen = std::collections::HashSet::new();
    let raw: Vec<SocketAddr> = iter
        .map(|addr| SocketAddr::new(addr.ip(), 0))
        .filter(|addr| seen.insert(addr.ip()))
        .collect();
    if raw.is_empty() {
        return (Vec::new(), false);
    }
    let filtered = filter_public_addrs(host, raw);
    let saw_non_public = filtered.is_empty();
    (filtered, saw_non_public)
}

async fn resolve_via_hickory(resolver: &TokioResolver, host: &str) -> (Vec<SocketAddr>, bool) {
    let Ok(lookup) = resolver.lookup_ip(host).await else {
        return (Vec::new(), false);
    };
    let raw: Vec<SocketAddr> = lookup
        .into_iter()
        .map(|address| SocketAddr::new(address, 0))
        .collect();
    if raw.is_empty() {
        return (Vec::new(), false);
    }
    let filtered = filter_public_addrs(host, raw);
    let saw_non_public = filtered.is_empty();
    (filtered, saw_non_public)
}

fn finish_resolved(
    host: &str,
    addrs: Vec<SocketAddr>,
    saw_non_public: bool,
) -> Result<Addrs, Box<dyn std::error::Error + Send + Sync>> {
    if !addrs.is_empty() {
        cache_put_dns(host, &addrs);
        let boxed: Addrs = Box::new(addrs.into_iter());
        return Ok(boxed);
    }
    if saw_non_public {
        Err(Box::new(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("{host} resolved only to non-public addresses"),
        )))
    } else {
        Err(Box::new(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("DNS lookup failed for {host}"),
        )))
    }
}

impl Resolve for FallbackResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let primary = Arc::clone(&GLOBAL_RESOLVER);
        let fallback = Arc::clone(&FALLBACK_RESOLVER);
        Box::pin(async move {
            let host = name.as_str().to_string();
            let clean = host.trim().trim_end_matches('.');

            if let Ok(ip) = clean.parse::<std::net::IpAddr>() {
                let filtered = filter_public_addrs(&host, vec![SocketAddr::new(ip, 0)]);
                if filtered.is_empty() {
                    return finish_resolved(&host, Vec::new(), true);
                }
                let boxed: Addrs = Box::new(filtered.into_iter());
                return Ok(boxed);
            }

            if let Some(cached) = cache_get_dns(&host) {
                let boxed: Addrs = Box::new(cached.into_iter());
                return Ok(boxed);
            }

            let mut saw_non_public = false;

            if name_allows_non_public(&host) {
                let (os_addrs, os_np) = resolve_via_os(&host).await;
                saw_non_public |= os_np;
                if !os_addrs.is_empty() {
                    return finish_resolved(&host, os_addrs, saw_non_public);
                }
                let (prim_addrs, prim_np) = resolve_via_hickory(&primary, &host).await;
                saw_non_public |= prim_np;
                return finish_resolved(&host, prim_addrs, saw_non_public);
            }

            if cfg!(target_os = "android") {
                // On mobile data (e.g. Jio/Airtel/IPv6 LTE), ISP DNS frequently blocks
                // streaming domains or drops raw UDP/TCP port 53. Try DoH over 443 first,
                // then fall back to Android netd (lookup_host) and public UDP/TCP DNS.
                let (doh_addrs, doh_np) = resolve_via_doh(&host).await;
                saw_non_public |= doh_np;
                if !doh_addrs.is_empty() {
                    return finish_resolved(&host, doh_addrs, saw_non_public);
                }

                let (os_addrs, os_np) = resolve_via_os(&host).await;
                saw_non_public |= os_np;
                if !os_addrs.is_empty() {
                    return finish_resolved(&host, os_addrs, saw_non_public);
                }

                let (fb_addrs, fb_np) = resolve_via_hickory(&fallback, &host).await;
                saw_non_public |= fb_np;
                return finish_resolved(&host, fb_addrs, saw_non_public);
            }

            let (prim_addrs, prim_np) = resolve_via_hickory(&primary, &host).await;
            saw_non_public |= prim_np;
            if !prim_addrs.is_empty() {
                return finish_resolved(&host, prim_addrs, saw_non_public);
            }

            let (fb_addrs, fb_np) = resolve_via_hickory(&fallback, &host).await;
            saw_non_public |= fb_np;
            if !fb_addrs.is_empty() {
                return finish_resolved(&host, fb_addrs, saw_non_public);
            }

            let (os_addrs, os_np) = resolve_via_os(&host).await;
            saw_non_public |= os_np;
            if !os_addrs.is_empty() {
                return finish_resolved(&host, os_addrs, saw_non_public);
            }

            let (doh_addrs, doh_np) = resolve_via_doh(&host).await;
            saw_non_public |= doh_np;
            finish_resolved(&host, doh_addrs, saw_non_public)
        })
    }
}

pub fn http_client_builder_base() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 10 {
                attempt.error("too many redirects")
            } else if !crate::proxy::is_safe_proxy_url(attempt.url().as_str())
                || (attempt.url().scheme() == "http"
                    && attempt
                        .previous()
                        .last()
                        .is_some_and(|u| u.scheme() == "https"))
            {
                attempt.stop()
            } else {
                attempt.follow()
            }
        }))
        .dns_resolver(Arc::new(FallbackResolver::new()))
        .tcp_nodelay(true)
        .tcp_keepalive(Some(std::time::Duration::from_secs(45)))
        .pool_idle_timeout(Some(std::time::Duration::from_secs(90)))
        .pool_max_idle_per_host(8)
        .connect_timeout(std::time::Duration::from_secs(15))
}

pub fn http_client_builder() -> reqwest::ClientBuilder {
    http_client_builder_base().timeout(std::time::Duration::from_secs(60))
}

pub fn build_http_client<F>(make: F) -> reqwest::Client
where
    F: Fn() -> reqwest::ClientBuilder,
{
    match make().build() {
        Ok(client) => client,
        Err(e) => {
            log::error!("http client build failed ({e}); retrying without proxy env");
            make()
                .no_proxy()
                .build()
                .expect("http client build failed even without proxy")
        }
    }
}

pub async fn read_capped(resp: reqwest::Response, max_bytes: usize) -> Result<Vec<u8>, String> {
    use futures::StreamExt;
    let mut out = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| e.to_string())?;
        if out.len().saturating_add(chunk.len()) > max_bytes {
            return Err(format!("response exceeds {max_bytes} byte cap"));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

pub async fn read_capped_text(resp: reqwest::Response, max_bytes: usize) -> Result<String, String> {
    let bytes = read_capped(resp, max_bytes).await?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

pub async fn probe_url(url: &str, timeout: std::time::Duration) -> bool {
    static PROBE_CLIENT: std::sync::LazyLock<reqwest::Client> =
        std::sync::LazyLock::new(|| build_http_client(http_client_builder_base));
    match tokio::time::timeout(timeout, PROBE_CLIENT.head(url).send()).await {
        Ok(Ok(resp)) if resp.status().is_success() || resp.status().is_redirection() => {
            return true;
        }
        Ok(Ok(resp)) => {
            log::debug!(
                "probe HEAD non-success for {}: {}",
                crate::logging::sanitize_url(url),
                resp.status()
            );
        }
        Ok(Err(e)) => {
            log::debug!(
                "probe HEAD error for {}: {e}",
                crate::logging::sanitize_url(url)
            );
        }
        Err(_) => {
            log::debug!(
                "probe HEAD timed out for {}",
                crate::logging::sanitize_url(url)
            );
        }
    }
    match tokio::time::timeout(
        timeout,
        PROBE_CLIENT
            .get(url)
            .header(reqwest::header::RANGE, "bytes=0-0")
            .send(),
    )
    .await
    {
        Ok(Ok(resp)) => resp.status().is_success() || resp.status().is_redirection(),
        Ok(Err(e)) => {
            log::debug!(
                "probe GET error for {}: {e}",
                crate::logging::sanitize_url(url)
            );
            false
        }
        Err(_) => false,
    }
}

pub fn is_http_url(source: &str) -> bool {
    let trimmed = source.trim();
    trimmed
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("http://"))
        || trimmed
            .get(..8)
            .is_some_and(|p| p.eq_ignore_ascii_case("https://"))
}

pub fn encode_path_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for c in segment.chars() {
        if matches!(c, '/' | '?' | '#' | '\\' | '%' | ' ') || c.is_control() {
            for byte in c.encode_utf8(&mut [0u8; 4]).bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub fn open_external_url(url: &str) -> std::io::Result<()> {
    if crate::config::is_test_environment() {
        return Ok(());
    }
    open::that(url)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_config_contains_public_resolvers() {
        let config = fallback_config();
        let servers = config.name_servers();
        assert_eq!(servers.len(), 6);
        for expected in ["1.1.1.1", "8.8.8.8", "9.9.9.9"] {
            let ip: std::net::IpAddr = expected.parse().unwrap();
            assert!(
                servers.iter().any(|server| server.ip == ip),
                "missing fallback resolver {expected}"
            );
        }
    }

    #[tokio::test]
    async fn built_resolver_prefers_ipv4_and_ipv6_lookup() {
        let resolver = build_resolver();
        assert_eq!(
            resolver.options().ip_strategy,
            LookupIpStrategy::Ipv4AndIpv6
        );
    }

    #[tokio::test]
    async fn probe_url_falls_back_from_head_to_ranged_get() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            for _ in 0..2 {
                if let Ok((mut stream, _)) = listener.accept().await {
                    let mut buf = [0u8; 1024];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    if req.starts_with("HEAD ") {
                        let _ = stream
                            .write_all(
                                b"HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\n\r\n",
                            )
                            .await;
                    } else if req.starts_with("GET ")
                        && req.to_ascii_lowercase().contains("range: bytes=0-0")
                    {
                        let _ = stream
                            .write_all(
                                b"HTTP/1.1 206 Partial Content\r\nContent-Length: 1\r\n\r\nX",
                            )
                            .await;
                    } else {
                        let _ = stream
                            .write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n")
                            .await;
                    }
                }
            }
        });
        let url = format!("http://{addr}/video.mkv");
        assert!(probe_url(&url, std::time::Duration::from_secs(2)).await);
    }
    #[test]
    fn test_is_http_url() {
        assert!(is_http_url("http://example.com"));
        assert!(is_http_url("https://example.com/playlist.m3u8"));
        assert!(is_http_url("   https://example.com   "));
        assert!(!is_http_url("/local/path/file.m3u"));
        assert!(!is_http_url("stremio://addon.example.com"));
        assert!(!is_http_url(""));
    }

    #[test]
    fn test_filter_public_addrs_blocks_rebinding_but_allows_intentional_lan() {
        let loopback = SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), 0);
        let private = SocketAddr::new(
            std::net::IpAddr::V4(std::net::Ipv4Addr::new(192, 168, 1, 5)),
            0,
        );
        let public = SocketAddr::new(
            std::net::IpAddr::V4(std::net::Ipv4Addr::new(93, 184, 216, 34)),
            0,
        );
        assert!(filter_public_addrs("127.0.0.1.nip.io", vec![loopback]).is_empty());
        assert_eq!(
            filter_public_addrs("cdn.example.com", vec![loopback, public]),
            vec![public]
        );
        assert_eq!(
            filter_public_addrs("172.16.50.7", vec![private]),
            vec![private]
        );
        assert_eq!(
            filter_public_addrs("router.local", vec![private]),
            vec![private]
        );
        assert_eq!(
            filter_public_addrs("127.0.0.1", vec![loopback]),
            vec![loopback]
        );
        let link_local = SocketAddr::new(
            std::net::IpAddr::V4(std::net::Ipv4Addr::new(169, 254, 169, 254)),
            0,
        );
        assert!(filter_public_addrs("169.254.169.254", vec![link_local]).is_empty());
        assert_eq!(
            filter_public_addrs("127.0.0.1.", vec![loopback]),
            vec![loopback]
        );
        let mapped = SocketAddr::new(
            std::net::IpAddr::V6(std::net::Ipv6Addr::from([
                0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff, 169, 254, 169, 254,
            ])),
            0,
        );
        assert!(filter_public_addrs("::ffff:169.254.169.254", vec![mapped]).is_empty());
    }

    #[tokio::test]
    async fn test_read_capped_enforces_limit() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            for _ in 0..2 {
                if let Ok((mut stream, _)) = listener.accept().await {
                    let mut buf = [0u8; 1024];
                    let _ = stream.read(&mut buf).await;
                    let _ = stream
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\n0123456789",
                        )
                        .await;
                }
            }
        });
        let url = format!("http://{addr}/data");
        let client = reqwest::Client::new();

        let resp = client.get(&url).send().await.unwrap();
        assert!(read_capped(resp, 4).await.is_err());

        let resp = client.get(&url).send().await.unwrap();
        assert_eq!(read_capped(resp, 64).await.unwrap(), b"0123456789");
    }

    #[test]
    fn parse_doh_json_ips_extracts_a_and_aaaa_ignoring_cname_and_duplicates() {
        let payload = br#"{
            "Status": 0,
            "Answer": [
                {"name": "example.com.", "type": 5, "TTL": 300, "data": "alias.example.com."},
                {"name": "alias.example.com.", "type": 1, "TTL": 60, "data": "93.184.216.34"},
                {"name": "alias.example.com.", "type": 1, "TTL": 60, "data": "93.184.216.34"},
                {"name": "alias.example.com.", "type": 28, "TTL": 60, "data": "2606:2800:220:1:248:1893:25c8:1946"}
            ]
        }"#;
        let ips = parse_doh_json_ips(payload);
        assert_eq!(
            ips,
            vec![
                "93.184.216.34".parse::<std::net::IpAddr>().unwrap(),
                "2606:2800:220:1:248:1893:25c8:1946"
                    .parse::<std::net::IpAddr>()
                    .unwrap(),
            ]
        );
    }

    #[test]
    fn parse_doh_json_ips_ignores_nonzero_status() {
        let payload = br#"{
            "Status": 3,
            "Answer": [
                {"name": "blocked.example.", "type": 1, "TTL": 60, "data": "93.184.216.34"}
            ]
        }"#;
        assert!(parse_doh_json_ips(payload).is_empty());
        assert!(parse_doh_json_ips(b"not-json").is_empty());
    }

    #[test]
    fn valid_dns_query_host_rejects_query_injection() {
        assert!(is_valid_dns_query_host("api6.aoneroom.com"));
        assert!(is_valid_dns_query_host("watchanimeworld.ro"));
        assert!(!is_valid_dns_query_host(""));
        assert!(!is_valid_dns_query_host("evil.com&type=TXT"));
        assert!(!is_valid_dns_query_host("bad host"));
    }

    #[tokio::test]
    async fn fallback_resolver_direct_ip_and_loopback_filtering() {
        use reqwest::dns::Resolve;
        use std::str::FromStr;

        let resolver = FallbackResolver::new();
        let pub_name = reqwest::dns::Name::from_str("93.184.216.34").unwrap();
        let resolved: Vec<SocketAddr> = resolver.resolve(pub_name).await.unwrap().collect();
        assert_eq!(
            resolved,
            vec![SocketAddr::new(
                "93.184.216.34".parse::<std::net::IpAddr>().unwrap(),
                0
            )]
        );

        let link_local = reqwest::dns::Name::from_str("169.254.169.254").unwrap();
        assert!(resolver.resolve(link_local).await.is_err());
    }
}
