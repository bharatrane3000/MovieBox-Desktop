use super::{hubcloud, parser};
use crate::providers::models::{
    CatalogItem, MediaDetails, PlaybackSource, ProviderKind, Release, ResolutionIntent,
};
use reqwest::Url;

const DEFAULT_BASE_URL: &str = "https://4khdhub.lol/";
const FALLBACK_BASE_URLS: &[&str] = &[
    "https://4khdhub.lol/",
    "https://4khdhub.fans/",
    "https://4khdhub.dad/",
];
const BROWSER_UA: &str = crate::net::DEFAULT_BROWSER_USER_AGENT;

#[derive(thiserror::Error, Debug)]
pub enum FourKHdHubError {
    #[error("network error: {0}")]
    Network(#[from] reqwest::Error),
    #[error("invalid provider URL: {0}")]
    InvalidUrl(String),
    #[error("parse error: {0}")]
    Parse(String),
    #[error("no playable mirrors: {0}")]
    NoPlayableMirror(String),
}
type PageCache = std::sync::Arc<std::sync::Mutex<Option<(String, std::time::Instant, String)>>>;

#[derive(Clone)]
pub struct FourKHdHubClient {
    client: reqwest::Client,
    base_url: std::sync::Arc<std::sync::RwLock<Url>>,
    custom_base: bool,
    page_cache: PageCache,
}

impl FourKHdHubClient {
    pub fn new() -> Result<Self, FourKHdHubError> {
        match std::env::var("MOVIEBOX_FOURKHDHUB_URL") {
            Ok(env_base) if !env_base.trim().is_empty() => Self::with_base_url(&env_base),
            _ => Self::build(DEFAULT_BASE_URL, false),
        }
    }

    pub fn with_base_url(base: &str) -> Result<Self, FourKHdHubError> {
        Self::build(base, true)
    }

    fn build(base: &str, custom_base: bool) -> Result<Self, FourKHdHubError> {
        let base_url =
            Url::parse(base).map_err(|_| FourKHdHubError::InvalidUrl(base.to_string()))?;
        if base_url.scheme() != "https" {
            return Err(FourKHdHubError::InvalidUrl(base.to_string()));
        }
        Ok(Self {
            client: build_client(),
            base_url: std::sync::Arc::new(std::sync::RwLock::new(base_url)),
            custom_base,
            page_cache: std::sync::Arc::new(std::sync::Mutex::new(None)),
        })
    }

    fn active_base_url(&self) -> Url {
        self.base_url
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn set_active_base_url(&self, next: Url) {
        if let Ok(mut guard) = self.base_url.write() {
            *guard = next;
        }
    }

    pub async fn search(&self, query: &str) -> Result<Vec<CatalogItem>, FourKHdHubError> {
        let mut dummy = self.active_base_url();
        dummy.set_path("/");
        dummy.set_query(None);
        dummy.query_pairs_mut().append_pair("s", query);
        let rel = match dummy.query() {
            Some(q) => format!("/?{q}"),
            None => "/".to_string(),
        };
        let (resolved_base, html) = self.fetch_path_with_failover(&rel).await?;
        parser::parse_search(&resolved_base, &html)
    }

    pub async fn browse_category(
        &self,
        category: &str,
        page: usize,
    ) -> Result<Vec<CatalogItem>, FourKHdHubError> {
        let page = page.max(1);
        let base_path = match category.trim().to_ascii_lowercase().as_str() {
            "latest" | "all" => String::new(),
            "movies" => "category/movies/".to_string(),
            "hindi" | "hindi-movies" => "category/hindi-movies/".to_string(),
            "english" | "english-movies" => "category/english-movies/".to_string(),
            "2160p-hdr" | "2160p" | "4k" => "category/2160p-HDR/".to_string(),
            "hindi-series" => "category/hindi-series/".to_string(),
            "series" => "category/series/".to_string(),
            other => {
                let clean: String = other
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                    .collect();
                if clean.is_empty() {
                    "category/movies/".to_string()
                } else {
                    format!("category/{clean}/")
                }
            }
        };
        let rel = if page <= 1 {
            format!("/{base_path}")
        } else {
            format!("/{base_path}page/{page}/")
        };
        let (resolved_base, html) = self.fetch_path_with_failover(&rel).await?;
        parser::parse_search(&resolved_base, &html)
    }

    async fn fetch_cached_page(&self, id: &str) -> Result<String, FourKHdHubError> {
        let url = self.provider_url(id)?;
        let rel = match url.query() {
            Some(q) => format!("{}?{q}", url.path()),
            None => url.path().to_string(),
        };
        if let Ok(lock) = self.page_cache.lock()
            && let Some((cached_key, ts, html)) = lock.as_ref()
            && cached_key == &rel
            && ts.elapsed() < std::time::Duration::from_secs(60)
        {
            return Ok(html.clone());
        }
        let (_, html) = self.fetch_path_with_failover(&rel).await?;
        if let Ok(mut lock) = self.page_cache.lock() {
            *lock = Some((rel, std::time::Instant::now(), html.clone()));
        }
        Ok(html)
    }

    pub async fn details(&self, id: &str) -> Result<MediaDetails, FourKHdHubError> {
        let html = self.fetch_cached_page(id).await?;
        parser::parse_details(id, &html)
    }

    pub async fn releases(
        &self,
        id: &str,
        season: usize,
        episode: usize,
    ) -> Result<Vec<Release>, FourKHdHubError> {
        let html = self.fetch_cached_page(id).await?;
        parser::parse_releases(&html, season, episode)
    }

    pub async fn resolve_release(
        &self,
        release: &Release,
        intent: ResolutionIntent,
    ) -> Result<PlaybackSource, FourKHdHubError> {
        if release.provider != ProviderKind::FourKHdHub {
            return Err(FourKHdHubError::Parse(
                "release belongs to another provider".into(),
            ));
        }
        let referer = self
            .active_base_url()
            .as_str()
            .trim_end_matches('/')
            .to_string();
        use futures::StreamExt;
        let mut resolve_tasks = futures::stream::FuturesUnordered::new();
        for mirror in release.mirrors.iter().take(12) {
            let client = self.client.clone();
            let mirror_url = mirror.resolver_url.clone();
            let mirror_label = mirror.label.clone();
            let mirror_headers = mirror.headers.clone();
            resolve_tasks.push(async move {
                let fetch = async {
                    if mirror_url.contains("hubcloud.") {
                        hubcloud::resolve(&client, &mirror_url, intent).await
                    } else if mirror_url.contains("hubdrive.") {
                        hubcloud::resolve_hubdrive(&client, &mirror_url, intent).await
                    } else if mirror_url.contains("greenmotors.")
                        || mirror_url.contains("greenmountmotors.")
                    {
                        hubcloud::resolve_greenmotors(&client, &mirror_url, intent).await
                    } else {
                        hubcloud::validate_playback_url(&mirror_url)
                            .map(|url| vec![(url, mirror_label, mirror_headers)])
                    }
                };
                tokio::time::timeout(std::time::Duration::from_millis(15000), fetch)
                    .await
                    .map_err(|_| {
                        FourKHdHubError::NoPlayableMirror("mirror resolver timed out".into())
                    })
                    .and_then(|res| res)
            });
        }

        let mut preflight_tasks = futures::stream::FuturesUnordered::new();
        let mut seen = std::collections::HashSet::new();
        let mut spawned_preflights = 0usize;
        let mut fallbacks = Vec::new();

        loop {
            tokio::select! {
                Some(resolve_res) = resolve_tasks.next(), if !resolve_tasks.is_empty() => {
                    if let Ok(mut cand_list) = resolve_res {
                        cand_list.sort_by_key(|(url, label, _)| hubcloud::score(url, label, intent));
                        for (url, label, headers) in cand_list {
                            if spawned_preflights >= 6 || !seen.insert(url.clone()) {
                                continue;
                            }
                            spawned_preflights += 1;
                            let cand_score = hubcloud::score(&url, &label, intent);
                            let this = self.clone();
                            let mut merged = headers;
                            if !merged
                                .iter()
                                .any(|(name, _)| name.eq_ignore_ascii_case("referer"))
                            {
                                merged.push(("Referer".to_string(), referer.clone()));
                            }
                            if !merged
                                .iter()
                                .any(|(name, _)| name.eq_ignore_ascii_case("user-agent"))
                            {
                                merged.push(("User-Agent".to_string(), BROWSER_UA.to_string()));
                            }
                            preflight_tasks.push(async move {
                                let (playable_url, is_seekable) =
                                    this.preflight_with_seekable(&url, &merged).await?;
                                let resolved_score =
                                    cand_score.min(hubcloud::score(&playable_url, &label, intent));
                                Ok::<_, FourKHdHubError>((
                                    is_seekable,
                                    resolved_score,
                                    playable_url,
                                    label,
                                    merged,
                                ))
                            });
                        }
                    }
                }
                Some(preflight_res) = preflight_tasks.next(), if !preflight_tasks.is_empty() => {
                    if let Ok((is_seekable, resolved_score, playable_url, label, headers)) =
                        preflight_res
                    {
                        if is_seekable && resolved_score == 0 {
                            log::info!(
                                "4KHDHub seekable mirror playable: {label} ({})",
                                crate::logging::sanitize_url(&playable_url)
                            );
                            return Ok(PlaybackSource {
                                provider: ProviderKind::FourKHdHub,
                                url: playable_url,
                                headers,
                                subtitle: None,
                                source_label: label,
                                max_height: None,
                            });
                        }
                        fallbacks.push((is_seekable, resolved_score, playable_url, label, headers));
                    }
                }
                else => break,
            }
        }

        if spawned_preflights == 0 {
            return Err(FourKHdHubError::NoPlayableMirror(
                "no working mirror links extracted".into(),
            ));
        }
        fallbacks
            .sort_by_key(|(is_seekable, resolved_score, _, _, _)| (!*is_seekable, *resolved_score));
        if let Some((_, _, playable_url, label, headers)) = fallbacks.into_iter().next() {
            log::info!(
                "4KHDHub fallback mirror playable: {label} ({})",
                crate::logging::sanitize_url(&playable_url)
            );
            return Ok(PlaybackSource {
                provider: ProviderKind::FourKHdHub,
                url: playable_url,
                headers,
                subtitle: None,
                source_label: label,
                max_height: None,
            });
        }
        log::error!(
            "4KHDHub: no playable mirror for release {:?}",
            release.filename
        );
        Err(FourKHdHubError::NoPlayableMirror(
            "all candidate mirrors failed preflight".into(),
        ))
    }

    pub async fn preflight(
        &self,
        url: &str,
        headers: &[(String, String)],
    ) -> Result<String, FourKHdHubError> {
        self.preflight_with_seekable(url, headers)
            .await
            .map(|(u, _)| u)
    }

    async fn preflight_with_seekable(
        &self,
        url: &str,
        headers: &[(String, String)],
    ) -> Result<(String, bool), FourKHdHubError> {
        let probe = async {
            hubcloud::validate_playback_url(url)?;
            let mut request = self
                .client
                .get(url)
                .header(reqwest::header::RANGE, "bytes=0-8191");
            for (name, value) in headers {
                request = request.header(name, value);
            }
            let response = request.send().await?.error_for_status()?;
            let mut is_seekable = response.status() == reqwest::StatusCode::PARTIAL_CONTENT;
            let mut final_url = response.url().clone();
            hubcloud::validate_playback_url(final_url.as_str())?;
            let content_type = response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default()
                .to_ascii_lowercase();
            if content_type.contains("text/html")
                || content_type.contains("application/zip")
                || content_type.contains("text/plain")
            {
                let body_bytes = crate::net::read_capped(response, 64 * 1024)
                    .await
                    .unwrap_or_default();
                let body_lower = String::from_utf8_lossy(&body_bytes).to_ascii_lowercase();
                if body_reports_expired(&body_lower) {
                    return Err(FourKHdHubError::NoPlayableMirror(
                        "upstream mirror reported expired file link".into(),
                    ));
                }

                let wrapped = final_url
                    .query_pairs()
                    .find(|(name, _)| name == "link")
                    .map(|(_, value)| value.into_owned())
                    .filter(|value| value.starts_with("https://"))
                    .ok_or_else(|| {
                        FourKHdHubError::NoPlayableMirror(format!(
                            "invalid media content type: {content_type}"
                        ))
                    })?;
                hubcloud::validate_playback_url(&wrapped)?;
                let mut wrapped_request = self
                    .client
                    .get(&wrapped)
                    .header(reqwest::header::RANGE, "bytes=0-8191");
                for (name, value) in headers {
                    wrapped_request = wrapped_request.header(name, value);
                }
                let wrapped_response = wrapped_request.send().await?.error_for_status()?;
                is_seekable = wrapped_response.status() == reqwest::StatusCode::PARTIAL_CONTENT;
                final_url = wrapped_response.url().clone();
                hubcloud::validate_playback_url(final_url.as_str())?;
                let wrapped_type = wrapped_response
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|value| value.to_str().ok())
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if wrapped_type.contains("text/html")
                    || wrapped_type.contains("application/zip")
                    || wrapped_type.contains("text/plain")
                {
                    let wrapped_bytes = crate::net::read_capped(wrapped_response, 64 * 1024)
                        .await
                        .unwrap_or_default();
                    let wrapped_lower =
                        String::from_utf8_lossy(&wrapped_bytes).to_ascii_lowercase();
                    if body_reports_expired(&wrapped_lower) {
                        return Err(FourKHdHubError::NoPlayableMirror(
                            "upstream mirror reported expired file link".into(),
                        ));
                    }
                    return Err(FourKHdHubError::NoPlayableMirror(format!(
                        "invalid wrapped media content type: {wrapped_type}"
                    )));
                }
            }
            Ok((final_url.to_string(), is_seekable))
        };

        tokio::time::timeout(std::time::Duration::from_millis(3500), probe)
            .await
            .map_err(|_| {
                FourKHdHubError::NoPlayableMirror("mirror preflight probe timed out (3.5s)".into())
            })?
    }

    async fn fetch_path_with_failover(
        &self,
        rel_path_and_query: &str,
    ) -> Result<(Url, String), FourKHdHubError> {
        let active = self.active_base_url();
        let mut bases = vec![active];
        if !self.custom_base {
            for candidate in FALLBACK_BASE_URLS {
                if let Ok(u) = Url::parse(candidate) {
                    if !bases.iter().any(|existing| existing.host_str() == u.host_str()) {
                        bases.push(u);
                    }
                }
            }
        }

        let mut last_err: Option<FourKHdHubError> = None;
        for base in bases {
            let Ok(url) = base.join(rel_path_and_query.trim_start_matches('/')) else {
                continue;
            };
            match self.fetch_text_with_final_url(url).await {
                Ok((final_base, html)) => {
                    if !self.custom_base {
                        self.set_active_base_url(final_base.clone());
                    }
                    return Ok((final_base, html));
                }
                Err(err) => {
                    log::warn!("4KHDHub mirror {} failed: {err}", base);
                    last_err = Some(err);
                }
            }
        }
        Err(last_err.unwrap_or_else(|| FourKHdHubError::InvalidUrl(rel_path_and_query.into())))
    }

    async fn fetch_text_with_final_url(&self, url: Url) -> Result<(Url, String), FourKHdHubError> {
        let response = self.client.get(url).send().await?.error_for_status()?;
        let mut base = response.url().clone();
        base.set_path("/");
        base.set_query(None);
        base.set_fragment(None);
        let text = crate::net::read_capped_text(response, 8 * 1024 * 1024)
            .await
            .map_err(FourKHdHubError::Parse)?;
        Ok((base, text))
    }

    fn provider_url(&self, id: &str) -> Result<Url, FourKHdHubError> {
        let active = self.active_base_url();
        let url = active
            .join(id.trim_start_matches('/'))
            .map_err(|_| FourKHdHubError::InvalidUrl(id.to_string()))?;
        let allowed_fallback = !self.custom_base
            && url.host_str().is_some_and(|h| {
                FALLBACK_BASE_URLS
                    .iter()
                    .filter_map(|u| Url::parse(u).ok())
                    .any(|fb| fb.host_str() == Some(h))
            });
        if url.host_str() != active.host_str() && !allowed_fallback {
            return Err(FourKHdHubError::InvalidUrl(id.to_string()));
        }
        Ok(url)
    }
}

fn body_reports_expired(body_lower: &str) -> bool {
    [
        "failed to extract link",
        "token expired",
        "file not found",
        "404 not found",
        "link has expired",
        "expired",
        "access denied",
        "downloadquotaexceeded",
        "generate link again",
    ]
    .iter()
    .any(|p| body_lower.contains(p))
}

fn build_client() -> reqwest::Client {
    crate::net::build_http_client(|| {
        crate::net::http_client_builder()
            .timeout(std::time::Duration::from_secs(20))
            .connect_timeout(std::time::Duration::from_secs(5))
            .user_agent(BROWSER_UA)
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() >= 5 {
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
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn rejects_non_fourkhdhub_release() {
        let client = FourKHdHubClient::new().expect("client creation");
        let release = Release {
            provider: ProviderKind::MovieBox,
            filename: "test.mkv".into(),
            quality: None,
            codec: None,
            language: None,
            size_bytes: None,
            season: None,
            episode: None,
            mirrors: Vec::new(),
            resource_id: None,
        };
        assert!(
            client
                .resolve_release(&release, ResolutionIntent::Playback)
                .await
                .is_err()
        );
    }

    #[test]
    fn validates_provider_url_host_matching() {
        let client = FourKHdHubClient::new().expect("client creation");
        assert!(client.provider_url("movie/inception-2010").is_ok());
        assert!(client.provider_url("https://evil.com/movie").is_err());
    }

    #[tokio::test]
    async fn preflight_blocks_loopback_ssrf_and_prioritizes_seekable_mirrors() {
        let client = FourKHdHubClient::new().expect("client");
        assert!(
            client
                .preflight("http://127.0.0.1:8080/video.mkv", &[])
                .await
                .is_err()
        );

        let mut candidates = [
            (
                false,
                0_u8,
                "https://r2.dev/unseekable.mkv",
                "10Gbps Server",
            ),
            (false, 4_u8, "https://workers.dev/quota.mkv", "HubCloud"),
            (
                true,
                1_u8,
                "https://pixeldrain.dev/seekable.mkv",
                "PixelDrain",
            ),
        ];
        candidates.sort_by_key(|(is_seekable, score, _, _)| (!*is_seekable, *score));
        assert_eq!(candidates[0].2, "https://pixeldrain.dev/seekable.mkv");
        assert_eq!(candidates[1].2, "https://r2.dev/unseekable.mkv");
        assert_eq!(candidates[2].2, "https://workers.dev/quota.mkv");
    }
}
