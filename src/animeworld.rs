use std::collections::HashSet;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use futures::future::join_all;
use scraper::{Html, Selector};
use serde::{Deserialize, Serialize};

use crate::net;

pub const ANIMEWORLD_ORIGIN: &str = "https://watchanimeworld.ro";
pub const NEKOMUX_REFERER: &str = "https://player.nekomux.com/";
const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnimeCard {
    pub id: String,
    pub url: String,
    pub title: String,
    pub poster_url: Option<String>,
    pub badge: Option<String>,
    pub media_type: String,
    pub is_movie: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnimeSection {
    pub title: String,
    pub items: Vec<AnimeCard>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnimeBrowseResult {
    pub category: String,
    pub page: usize,
    pub sections: Vec<AnimeSection>,
    pub items: Vec<AnimeCard>,
    pub has_next: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnimeEpisode {
    pub id: String,
    pub url: String,
    pub season: usize,
    pub episode: usize,
    pub title: String,
    pub raw_num: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnimeSeason {
    pub season_number: usize,
    pub episodes: Vec<AnimeEpisode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnimeDetails {
    pub id: String,
    pub url: String,
    pub title: String,
    pub poster_url: Option<String>,
    pub description: Option<String>,
    pub year: Option<String>,
    pub duration: Option<String>,
    pub studio: Option<String>,
    pub network: Option<String>,
    pub status: Option<String>,
    pub media_type: String,
    pub is_series: bool,
    pub genres: Vec<String>,
    pub languages: Vec<String>,
    pub seasons: Vec<AnimeSeason>,
    pub initial_episode_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnimeStreamOption {
    pub id: String,
    pub label: String,
    pub server: String,
    pub stream_type: String,
    pub quality: String,
    pub language: Option<String>,
    pub lang_code: Option<String>,
    pub part_index: Option<usize>,
    pub audio_languages: Vec<String>,
    pub url: String,
    pub episode_url: String,
    pub nekomux_url: Option<String>,
    pub referer: String,
    pub downloadable: bool,
}

#[derive(Clone)]
pub struct AnimeWorldClient {
    http: reqwest::Client,
}

impl Default for AnimeWorldClient {
    fn default() -> Self {
        Self::new()
    }
}

impl AnimeWorldClient {
    pub fn new() -> Self {
        let http = net::build_http_client(|| {
            net::http_client_builder()
                .timeout(std::time::Duration::from_secs(25))
                .user_agent(net::DEFAULT_BROWSER_USER_AGENT)
        });
        Self { http }
    }

    pub async fn browse(
        &self,
        category: &str,
        page: usize,
    ) -> Result<AnimeBrowseResult, String> {
        let page = page.max(1);
        let cat = category.trim().to_ascii_lowercase();
        let target_url = category_url(&cat, page);
        let html = self.fetch_site_html(&target_url).await?;

        if (cat == "home" || cat == "popular" || cat == "latest") && page == 1 {
            let (sections, flat_items, has_next) = parse_home_sections(&html);
            return Ok(AnimeBrowseResult {
                category: cat,
                page,
                sections,
                items: flat_items,
                has_next,
            });
        }

        let (items, has_next) = parse_archive_page(&html);
        Ok(AnimeBrowseResult {
            category: cat,
            page,
            sections: Vec::new(),
            items,
            has_next,
        })
    }

    pub async fn search(&self, query: &str, page: usize) -> Result<AnimeBrowseResult, String> {
        let q = query.trim();
        if q.is_empty() {
            return Err("Search query cannot be empty.".to_string());
        }
        let page = page.max(1);
        let mut parsed = reqwest::Url::parse(ANIMEWORLD_ORIGIN).map_err(|e| e.to_string())?;
        if page > 1 {
            parsed.set_path(&format!("/page/{page}/"));
        }
        parsed.query_pairs_mut().append_pair("s", q);

        let html = self.fetch_site_html(parsed.as_str()).await?;
        let (items, has_next) = parse_archive_page(&html);
        Ok(AnimeBrowseResult {
            category: "search".to_string(),
            page,
            sections: Vec::new(),
            items,
            has_next,
        })
    }

    pub async fn details(&self, id_or_url: &str) -> Result<AnimeDetails, String> {
        let target_url = normalize_site_url(id_or_url)?;
        let mut initial_episode_url = None;

        let html = self.fetch_site_html(&target_url).await?;
        let (mut active_url, active_html) =
            if is_episode_page_without_eplister(&html) {
                if let Some(parent_url) = extract_parent_series_url(&html) {
                    if normalize_compare_url(&parent_url) != normalize_compare_url(&target_url) {
                        initial_episode_url = Some(target_url.clone());
                        match self.fetch_site_html(&parent_url).await {
                            Ok(parent_html) => (parent_url, parent_html),
                            Err(_) => (target_url.clone(), html),
                        }
                    } else {
                        (target_url.clone(), html)
                    }
                } else {
                    (target_url.clone(), html)
                }
            } else {
                (target_url.clone(), html)
            };

        let canonical = extract_canonical_url(&active_html)
            .filter(|u| is_allowed_site_url(u))
            .unwrap_or_else(|| active_url.clone());
        active_url = canonical;

        let mut details = parse_details_html(&active_html, &active_url);
        details.initial_episode_url = initial_episode_url;
        Ok(details)
    }

    pub async fn streams(&self, episode_url_or_id: &str) -> Result<Vec<AnimeStreamOption>, String> {
        let episode_url = normalize_site_url(episode_url_or_id)?;
        let html = self.fetch_site_html(&episode_url).await?;
        let mirrors = extract_mirror_iframes(&html);

        let nekomux_urls: Vec<String> = mirrors
            .iter()
            .filter(|(_, src)| is_nekomux_episode_url(src))
            .map(|(_, src)| src.clone())
            .collect();

        if nekomux_urls.is_empty() {
            let direct = direct_fallback_streams(&mirrors, &episode_url);
            if direct.is_empty() {
                return Err(
                    "No playable WatchAnimeWorld/Nekomux stream source was found for this episode."
                        .to_string(),
                );
            }
            return Ok(direct);
        }

        let mut all_options = Vec::new();
        for nekomux_url in nekomux_urls {
            match self.fetch_nekomux_streams(&nekomux_url, &episode_url).await {
                Ok(mut opts) => all_options.append(&mut opts),
                Err(err) => log::warn!("nekomux stream fetch failed for {nekomux_url}: {err}"),
            }
        }

        if all_options.is_empty() {
            return Err("Unable to resolve playable streams from Nekomux for this episode.".to_string());
        }

        // Put HLS R2 first, then Edge, then Blogger MP4s
        all_options.sort_by_key(|o| match (o.stream_type.as_str(), o.server.as_str()) {
            ("hls", "r2") => 0,
            ("hls", "edge") => 1,
            ("hls", _) => 2,
            ("mp4", _) => 3,
            _ => 4,
        });

        Ok(all_options)
    }

    pub async fn resolve_fresh_stream(
        &self,
        episode_url: &str,
        server: &str,
        lang_code: Option<&str>,
        part_index: Option<usize>,
    ) -> Result<AnimeStreamOption, String> {
        let streams = self.streams(episode_url).await?;
        if let Some(found) = streams.iter().find(|s| {
            s.server.eq_ignore_ascii_case(server)
                && s.lang_code.as_deref() == lang_code
                && s.part_index == part_index
        }) {
            return Ok(found.clone());
        }
        if let Some(lang) = lang_code {
            if let Some(found) = streams
                .iter()
                .find(|s| s.lang_code.as_deref() == Some(lang) && s.downloadable)
            {
                return Ok(found.clone());
            }
        }
        streams
            .into_iter()
            .find(|s| s.server.eq_ignore_ascii_case(server))
            .ok_or_else(|| "Requested stream server is no longer available.".to_string())
    }

    async fn fetch_site_html(&self, url: &str) -> Result<String, String> {
        let resp = self
            .http
            .get(url)
            .header(reqwest::header::REFERER, format!("{ANIMEWORLD_ORIGIN}/"))
            .send()
            .await
            .map_err(|e| format!("Failed to reach watchanimeworld.ro: {e}"))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(format!("watchanimeworld.ro returned HTTP {status}"));
        }
        net::read_capped_text(resp, MAX_RESPONSE_BYTES).await
    }

    async fn fetch_nekomux_streams(
        &self,
        nekomux_episode_url: &str,
        site_episode_url: &str,
    ) -> Result<Vec<AnimeStreamOption>, String> {
        let base_ep = nekomux_episode_url
            .split('?')
            .next()
            .unwrap_or(nekomux_episode_url)
            .trim_end_matches('/')
            .to_string();
        let source_endpoint = format!("{base_ep}/source");

        let default_payload = self
            .fetch_nekomux_source(&source_endpoint, nekomux_episode_url)
            .await?;

        let mut servers = default_payload.servers.clone();
        if servers.is_empty() {
            servers = vec!["r2".to_string(), "edge".to_string(), "blogger".to_string()];
        }

        let extra_servers: Vec<String> = servers
            .iter()
            .skip(1)
            .filter(|s| !s.trim().is_empty())
            .cloned()
            .collect();

        let extra_futs = extra_servers.into_iter().map(|srv| {
            let endpoint = format!("{source_endpoint}?server={srv}");
            let referer = nekomux_episode_url.to_string();
            let this = self.clone();
            async move { (srv, this.fetch_nekomux_source(&endpoint, &referer).await) }
        });

        let extra_results = join_all(extra_futs).await;

        let mut payloads: Vec<(String, NekomuxSourceResponse)> = Vec::new();
        let primary_name = servers
            .first()
            .cloned()
            .unwrap_or_else(|| "r2".to_string());
        payloads.push((primary_name, default_payload));
        for (srv, res) in extra_results {
            if let Ok(p) = res {
                payloads.push((srv, p));
            }
        }

        // Inspect the first HLS master.m3u8 (if available) to list exact audio languages
        let first_hls_url = payloads
            .iter()
            .find_map(|(_, p)| {
                if p.kind == "hls" {
                    p.url.clone()
                } else {
                    None
                }
            });
        let detected_hls_langs = if let Some(m3u8_url) = first_hls_url {
            self.fetch_hls_audio_languages(&m3u8_url).await
        } else {
            Vec::new()
        };

        let mut out = Vec::new();
        let mut seen_urls = HashSet::new();

        for (srv, p) in payloads {
            if !p.ok {
                continue;
            }
            if p.kind == "hls" {
                if let Some(url) = p.url.filter(|u| net::is_http_url(u)) {
                    if !seen_urls.insert(url.clone()) {
                        continue;
                    }
                    let srv_upper = srv.to_ascii_uppercase();
                    let lang_summary = if detected_hls_langs.is_empty() {
                        "Multi-Audio".to_string()
                    } else {
                        detected_hls_langs.join(" / ")
                    };
                    out.push(AnimeStreamOption {
                        id: format!("nekomux:{srv}"),
                        label: format!("Nekomux {srv_upper} — Multi-Audio HLS ({lang_summary})"),
                        server: srv,
                        stream_type: "hls".to_string(),
                        quality: "Auto HD (HLS)".to_string(),
                        language: Some(lang_summary),
                        lang_code: None,
                        part_index: None,
                        audio_languages: detected_hls_langs.clone(),
                        url,
                        episode_url: site_episode_url.to_string(),
                        nekomux_url: Some(nekomux_episode_url.to_string()),
                        referer: NEKOMUX_REFERER.to_string(),
                        downloadable: false,
                    });
                }
            } else if p.kind == "blogger" {
                if let Some(blogger) = p.blogger {
                    for lang in blogger.languages {
                        let code = lang.code.trim().to_ascii_lowercase();
                        let display_lang = language_display_name(&code, lang.label.as_deref());
                        let total_parts = lang.parts.len();
                        for (idx, part) in lang.parts.into_iter().enumerate() {
                            if !net::is_http_url(&part.url) || !seen_urls.insert(part.url.clone()) {
                                continue;
                            }
                            let part_suffix = if total_parts > 1 {
                                format!(" (Part {}/{})", idx + 1, total_parts)
                            } else {
                                String::new()
                            };
                            let q_label = part
                                .quality
                                .as_deref()
                                .filter(|q| !q.trim().is_empty())
                                .unwrap_or("HD")
                                .to_string();
                            out.push(AnimeStreamOption {
                                id: format!("nekomux:blogger:{code}:{}", idx + 1),
                                label: format!("{display_lang} MP4{part_suffix} — Direct Video ({q_label})"),
                                server: "blogger".to_string(),
                                stream_type: "mp4".to_string(),
                                quality: q_label,
                                language: Some(display_lang.clone()),
                                lang_code: Some(code.clone()),
                                part_index: Some(idx),
                                audio_languages: vec![display_lang.clone()],
                                url: part.url,
                                episode_url: site_episode_url.to_string(),
                                nekomux_url: Some(nekomux_episode_url.to_string()),
                                referer: NEKOMUX_REFERER.to_string(),
                                downloadable: true,
                            });
                        }
                    }
                }
            }
        }

        Ok(out)
    }

    async fn fetch_nekomux_source(
        &self,
        endpoint: &str,
        referer: &str,
    ) -> Result<NekomuxSourceResponse, String> {
        let resp = self
            .http
            .get(endpoint)
            .header(reqwest::header::REFERER, referer)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if !resp.status().is_success() {
            return Err(format!("Nekomux returned HTTP {}", resp.status()));
        }
        let body = net::read_capped_text(resp, MAX_RESPONSE_BYTES).await?;
        serde_json::from_str(&body).map_err(|e| format!("Invalid Nekomux JSON: {e}"))
    }

    async fn fetch_hls_audio_languages(&self, m3u8_url: &str) -> Vec<String> {
        let Ok(resp) = self
            .http
            .get(m3u8_url)
            .header(reqwest::header::REFERER, NEKOMUX_REFERER)
            .send()
            .await
        else {
            return Vec::new();
        };
        if !resp.status().is_success() {
            return Vec::new();
        }
        let Ok(text) = net::read_capped_text(resp, 512 * 1024).await else {
            return Vec::new();
        };
        parse_hls_audio_languages(&text)
    }
}

#[derive(Debug, Deserialize)]
struct NekomuxSourceResponse {
    #[serde(default)]
    ok: bool,
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    servers: Vec<String>,
    #[serde(default)]
    blogger: Option<NekomuxBlogger>,
}

#[derive(Debug, Deserialize)]
struct NekomuxBlogger {
    #[serde(default)]
    languages: Vec<NekomuxLanguage>,
}

#[derive(Debug, Deserialize)]
struct NekomuxLanguage {
    #[serde(default)]
    code: String,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    parts: Vec<NekomuxPart>,
}

#[derive(Debug, Deserialize)]
struct NekomuxPart {
    #[serde(default)]
    url: String,
    #[serde(default)]
    quality: Option<String>,
}

fn category_url(cat: &str, page: usize) -> String {
    let base = match cat {
        "home" | "popular" | "latest" => ANIMEWORLD_ORIGIN.to_string(),
        "hindi" | "tamil" | "telugu" | "bengali" | "malayalam" | "kannada" => {
            format!("{ANIMEWORLD_ORIGIN}/language/{cat}/")
        }
        "crunchyroll" | "netflix" | "prime-video" | "disney" | "sony-yay" | "hungama-tv"
        | "cartoon-network" | "jio-cinema" => {
            format!("{ANIMEWORLD_ORIGIN}/network/{cat}/")
        }
        other => {
            let clean: String = other
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
                .collect();
            if clean.is_empty() {
                format!("{ANIMEWORLD_ORIGIN}/language/hindi/")
            } else {
                format!("{ANIMEWORLD_ORIGIN}/language/{clean}/")
            }
        }
    };

    if page <= 1 {
        base
    } else if base == ANIMEWORLD_ORIGIN {
        format!("{ANIMEWORLD_ORIGIN}/page/{page}/")
    } else {
        format!("{}page/{page}/", ensure_trailing_slash(&base))
    }
}

fn ensure_trailing_slash(s: &str) -> String {
    if s.ends_with('/') {
        s.to_string()
    } else {
        format!("{s}/")
    }
}

pub fn is_allowed_site_url(raw: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(raw) else {
        return false;
    };
    if !matches!(parsed.scheme(), "https" | "http") {
        return false;
    }
    matches!(
        parsed.host_str().map(|h| h.to_ascii_lowercase()).as_deref(),
        Some("watchanimeworld.ro") | Some("www.watchanimeworld.ro")
    )
}

fn is_nekomux_episode_url(raw: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(raw) else {
        return false;
    };
    parsed
        .host_str()
        .is_some_and(|h| h.eq_ignore_ascii_case("player.nekomux.com"))
        && parsed.path().starts_with("/episode/")
}

pub fn normalize_site_url(input: &str) -> Result<String, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("Missing AnimeWorld item id or URL.".to_string());
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        let mut parsed = reqwest::Url::parse(trimmed).map_err(|e| format!("Invalid URL: {e}"))?;
        if !is_allowed_site_url(parsed.as_str()) {
            return Err("Only watchanimeworld.ro URLs are permitted.".to_string());
        }
        let _ = parsed.set_scheme("https");
        return Ok(parsed.to_string());
    }

    let path = trimmed.trim_start_matches('/');
    let full = format!("{ANIMEWORLD_ORIGIN}/{path}");
    if !is_allowed_site_url(&full) {
        return Err("Invalid AnimeWorld slug.".to_string());
    }
    Ok(full)
}

fn normalize_compare_url(url: &str) -> String {
    url.trim_end_matches('/').to_ascii_lowercase()
}

fn clean_ws(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn normalize_image_url(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() || t.starts_with("data:") {
        return None;
    }
    if t.starts_with("//") {
        return Some(format!("https:{t}"));
    }
    if t.starts_with('/') {
        return Some(format!("{ANIMEWORLD_ORIGIN}{t}"));
    }
    if net::is_http_url(t) {
        return Some(t.to_string());
    }
    None
}

fn parse_card_element(el: scraper::ElementRef<'_>) -> Option<AnimeCard> {
    let a_sel = Selector::parse("a").ok()?;
    let img_sel = Selector::parse("img").ok()?;
    let tt_sel = Selector::parse(".tt").ok()?;
    let h2_sel = Selector::parse("h2").ok()?;
    let epx_sel = Selector::parse(".epx").ok()?;
    let typez_sel = Selector::parse(".typez").ok()?;

    let link = el.select(&a_sel).next()?;
    let href = link.value().attr("href")?.trim();
    let url = normalize_site_url(href).ok()?;

    let poster_url = el.select(&img_sel).next().and_then(|img| {
        img.value()
            .attr("data-lazy-src")
            .or_else(|| img.value().attr("data-src"))
            .or_else(|| img.value().attr("src"))
            .and_then(normalize_image_url)
    });

    let tt_title = el.select(&tt_sel).next().and_then(|tt| {
        let direct: String = tt
            .children()
            .filter_map(|node| node.value().as_text().map(|t| t.as_ref()))
            .collect::<Vec<_>>()
            .join(" ");
        let direct_clean = clean_ws(&direct);
        if !direct_clean.is_empty() {
            return Some(direct_clean);
        }
        let h2_clean = tt
            .select(&h2_sel)
            .next()
            .map(|h| clean_ws(&h.text().collect::<String>()))
            .unwrap_or_default();
        if !h2_clean.is_empty() {
            return Some(h2_clean);
        }
        let all_clean = clean_ws(&tt.text().collect::<String>());
        (!all_clean.is_empty()).then_some(all_clean)
    });

    let title = tt_title
        .or_else(|| link.value().attr("title").map(clean_ws))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Untitled Anime".to_string());

    let badge = el
        .select(&epx_sel)
        .next()
        .map(|b| clean_ws(&b.text().collect::<String>()))
        .filter(|s| !s.is_empty());

    let raw_type = el
        .select(&typez_sel)
        .next()
        .map(|t| clean_ws(&t.text().collect::<String>()))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "TV".to_string());

    let is_movie = raw_type.eq_ignore_ascii_case("movie");

    Some(AnimeCard {
        id: url.clone(),
        url,
        title,
        poster_url,
        badge,
        media_type: if is_movie { "Movie".to_string() } else { "Series".to_string() },
        is_movie,
    })
}

pub fn parse_home_sections(html: &str) -> (Vec<AnimeSection>, Vec<AnimeCard>, bool) {
    let doc = Html::parse_document(html);
    let bixbox_sel = Selector::parse("div.bixbox").unwrap();
    let heading_sel = Selector::parse("div.releases h2, div.releases h3").unwrap();
    let card_sel = Selector::parse("article.bs").unwrap();

    let mut sections = Vec::new();
    let mut flat = Vec::new();
    let mut seen_flat = HashSet::new();

    for bx in doc.select(&bixbox_sel) {
        let sec_title = bx
            .select(&heading_sel)
            .next()
            .map(|h| clean_ws(&h.text().collect::<String>()))
            .filter(|s| !s.is_empty());
        let Some(title) = sec_title else {
            continue;
        };

        let mut cards = Vec::new();
        let mut seen_sec = HashSet::new();
        for art in bx.select(&card_sel) {
            if let Some(card) = parse_card_element(art) {
                if seen_sec.insert(card.url.clone()) {
                    if seen_flat.insert(card.url.clone()) {
                        flat.push(card.clone());
                    }
                    cards.push(card);
                }
            }
        }
        if !cards.is_empty() {
            sections.push(AnimeSection { title, items: cards });
        }
    }

    if sections.is_empty() {
        let (items, has_next) = parse_archive_page(html);
        return (Vec::new(), items, has_next);
    }

    let has_next = detect_has_next(&doc);
    (sections, flat, has_next)
}

pub fn parse_archive_page(html: &str) -> (Vec<AnimeCard>, bool) {
    let doc = Html::parse_document(html);
    let card_sel = Selector::parse("article.bs").unwrap();
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    for art in doc.select(&card_sel) {
        if let Some(card) = parse_card_element(art) {
            if seen.insert(card.url.clone()) {
                items.push(card);
            }
        }
    }
    let has_next = detect_has_next(&doc);
    (items, has_next)
}

fn detect_has_next(doc: &Html) -> bool {
    let sel = Selector::parse(".hpage a.r, a.next.page-numbers, .pagination a.next").unwrap();
    doc.select(&sel).next().is_some()
}

fn is_episode_page_without_eplister(html: &str) -> bool {
    let doc = Html::parse_document(html);
    let ep_sel = Selector::parse(".eplister ul li a").unwrap();
    if doc.select(&ep_sel).next().is_some() {
        return false;
    }
    let player_sel = Selector::parse("#pembed, div.player-embed, select.mirror").unwrap();
    doc.select(&player_sel).next().is_some()
}

pub fn extract_parent_series_url(html: &str) -> Option<String> {
    let doc = Html::parse_document(html);
    let item_sel = Selector::parse(r#"[itemprop="itemListElement"]"#).unwrap();
    let pos_sel = Selector::parse(r#"meta[itemprop="position"]"#).unwrap();
    let link_sel = Selector::parse(r#"a[itemprop="item"], a"#).unwrap();

    for el in doc.select(&item_sel) {
        let is_pos_2 = el
            .select(&pos_sel)
            .next()
            .and_then(|m| m.value().attr("content"))
            .is_some_and(|c| c.trim() == "2");
        if is_pos_2 {
            if let Some(href) = el.select(&link_sel).next().and_then(|a| a.value().attr("href")) {
                if let Ok(url) = normalize_site_url(href) {
                    if normalize_compare_url(&url) != ANIMEWORLD_ORIGIN {
                        return Some(url);
                    }
                }
            }
        }
    }
    None
}

fn extract_canonical_url(html: &str) -> Option<String> {
    let doc = Html::parse_document(html);
    let sel = Selector::parse(r#"link[rel="canonical"]"#).unwrap();
    doc.select(&sel)
        .next()
        .and_then(|l| l.value().attr("href"))
        .map(|s| s.trim().to_string())
}

pub fn parse_episode_num(raw: &str) -> (usize, usize) {
    let clean = raw.trim();
    if let Some((s_str, e_str)) = clean.split_once(['x', 'X', ':']) {
        let season = parse_leading_digits(s_str).unwrap_or(1).max(1);
        let episode = parse_leading_digits(e_str).unwrap_or(1).max(1);
        return (season, episode);
    }
    if let Some(ep) = parse_leading_digits(clean) {
        return (1, ep.max(1));
    }
    (1, 1)
}

fn parse_leading_digits(s: &str) -> Option<usize> {
    let digits: String = s
        .trim()
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse().ok()
    }
}

pub fn parse_details_html(html: &str, url: &str) -> AnimeDetails {
    let doc = Html::parse_document(html);

    let title_sel = Selector::parse("h1.entry-title").unwrap();
    let title = doc
        .select(&title_sel)
        .next()
        .map(|h| clean_ws(&h.text().collect::<String>()))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Untitled Anime".to_string());

    let thumb_sel = Selector::parse(".thumb img, .bixbox .thumbook img").unwrap();
    let poster_url = doc.select(&thumb_sel).next().and_then(|img| {
        img.value()
            .attr("data-lazy-src")
            .or_else(|| img.value().attr("data-src"))
            .or_else(|| img.value().attr("src"))
            .and_then(normalize_image_url)
    });

    let desc_sel = Selector::parse(".entry-content").unwrap();
    let description = doc
        .select(&desc_sel)
        .next()
        .map(|d| clean_ws(&d.text().collect::<String>()))
        .filter(|s| !s.is_empty());

    let genres_sel = Selector::parse("div.genxed a").unwrap();
    let genres: Vec<String> = doc
        .select(&genres_sel)
        .map(|a| clean_ws(&a.text().collect::<String>()))
        .filter(|s| !s.is_empty())
        .collect();

    let mut year = None;
    let mut duration = None;
    let mut studio = None;
    let mut network = None;
    let mut status = None;
    let mut type_label = String::new();
    let mut languages = Vec::new();

    let spe_sel = Selector::parse(".spe span").unwrap();
    let lang_link_sel = Selector::parse(r#"a[href*="/language/"]"#).unwrap();
    for a in doc.select(&lang_link_sel) {
        let lang = clean_ws(&a.text().collect::<String>());
        if !lang.is_empty() && !languages.iter().any(|l: &String| l.eq_ignore_ascii_case(&lang)) {
            languages.push(lang);
        }
    }

    for span in doc.select(&spe_sel) {
        let full = clean_ws(&span.text().collect::<String>());
        if let Some((key, val)) = full.split_once(':') {
            let k = key.trim().to_ascii_lowercase();
            let v = clean_ws(val);
            if v.is_empty() {
                continue;
            }
            match k.as_str() {
                "released" | "year" => year = Some(v),
                "duration" => duration = Some(v),
                "studio" => studio = Some(v),
                "network" | "networks" => network = Some(v),
                "status" => status = Some(v),
                "type" => type_label = v,
                _ => {}
            }
        }
    }

    let ep_link_sel = Selector::parse(".eplister ul li a").unwrap();
    let ep_num_sel = Selector::parse(".epl-num").unwrap();
    let ep_title_sel = Selector::parse(".epl-title").unwrap();

    let mut episodes = Vec::new();
    let mut seen_ep_urls = HashSet::new();

    for a in doc.select(&ep_link_sel) {
        let Some(href) = a.value().attr("href") else {
            continue;
        };
        let Ok(ep_url) = normalize_site_url(href) else {
            continue;
        };
        if !seen_ep_urls.insert(ep_url.clone()) {
            continue;
        }
        let raw_num = a
            .select(&ep_num_sel)
            .next()
            .map(|n| clean_ws(&n.text().collect::<String>()))
            .unwrap_or_default();
        let (season, episode) = parse_episode_num(&raw_num);
        let ep_title = a
            .select(&ep_title_sel)
            .next()
            .map(|t| clean_ws(&t.text().collect::<String>()))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("Episode {episode}"));

        episodes.push(AnimeEpisode {
            id: ep_url.clone(),
            url: ep_url,
            season,
            episode,
            title: ep_title,
            raw_num,
        });
    }

    if episodes.is_empty() {
        let has_player = Selector::parse("#pembed, select.mirror")
            .ok()
            .is_some_and(|s| doc.select(&s).next().is_some());
        if has_player {
            episodes.push(AnimeEpisode {
                id: url.to_string(),
                url: url.to_string(),
                season: 1,
                episode: 1,
                title: title.clone(),
                raw_num: "1".to_string(),
            });
        }
    }

    episodes.sort_by_key(|e| (e.season, e.episode));

    let mut seasons_map: std::collections::BTreeMap<usize, Vec<AnimeEpisode>> =
        std::collections::BTreeMap::new();
    for ep in episodes {
        seasons_map.entry(ep.season).or_default().push(ep);
    }

    let seasons: Vec<AnimeSeason> = seasons_map
        .into_iter()
        .map(|(season_number, episodes)| AnimeSeason {
            season_number,
            episodes,
        })
        .collect();

    let total_eps: usize = seasons.iter().map(|s| s.episodes.len()).sum();
    let explicitly_movie = type_label.eq_ignore_ascii_case("movie");
    let is_series = !explicitly_movie || total_eps > 1;
    let media_type = if is_series {
        "Series".to_string()
    } else {
        "Movie".to_string()
    };

    AnimeDetails {
        id: url.to_string(),
        url: url.to_string(),
        title,
        poster_url,
        description,
        year,
        duration,
        studio,
        network,
        status,
        media_type,
        is_series,
        genres,
        languages,
        seasons,
        initial_episode_url: None,
    }
}

pub fn extract_mirror_iframes(html: &str) -> Vec<(String, String)> {
    let doc = Html::parse_document(html);
    let mut results = Vec::new();
    let mut seen = HashSet::new();

    if let Ok(sel) = Selector::parse("#pembed iframe") {
        for iframe in doc.select(&sel) {
            let src = iframe
                .value()
                .attr("src")
                .or_else(|| iframe.value().attr("data-src"))
                .unwrap_or("")
                .trim();
            if net::is_http_url(src) && seen.insert(src.to_string()) {
                results.push(("Primary Player".to_string(), src.to_string()));
            }
        }
    }

    if let Ok(opt_sel) = Selector::parse("select.mirror option") {
        for opt in doc.select(&opt_sel) {
            let Some(val) = opt.value().attr("value").map(str::trim) else {
                continue;
            };
            if val.is_empty() {
                continue;
            }
            let Ok(decoded_bytes) = base64::engine::general_purpose::STANDARD.decode(val) else {
                continue;
            };
            let decoded = String::from_utf8_lossy(&decoded_bytes);
            let frag = Html::parse_fragment(&decoded);
            if let Ok(if_sel) = Selector::parse("iframe") {
                for iframe in frag.select(&if_sel) {
                    let src = iframe
                        .value()
                        .attr("src")
                        .or_else(|| iframe.value().attr("data-src"))
                        .unwrap_or("")
                        .trim();
                    if net::is_http_url(src) && seen.insert(src.to_string()) {
                        let label = clean_ws(&opt.text().collect::<String>());
                        results.push((
                            if label.is_empty() {
                                "Mirror".to_string()
                            } else {
                                label
                            },
                            src.to_string(),
                        ));
                    }
                }
            }
        }
    }

    results
}

fn direct_fallback_streams(mirrors: &[(String, String)], episode_url: &str) -> Vec<AnimeStreamOption> {
    let mut out = Vec::new();
    for (idx, (label, src)) in mirrors.iter().enumerate() {
        let lower = src.to_ascii_lowercase();
        let is_hls = lower.contains(".m3u8");
        let is_mp4 = lower.contains(".mp4") || lower.contains(".mkv") || lower.contains(".webm");
        if is_hls || is_mp4 {
            out.push(AnimeStreamOption {
                id: format!("direct:{idx}"),
                label: format!("{label} ({})", if is_hls { "HLS" } else { "MP4" }),
                server: format!("mirror-{}", idx + 1),
                stream_type: if is_hls { "hls" } else { "mp4" }.to_string(),
                quality: "Auto".to_string(),
                language: None,
                lang_code: None,
                part_index: None,
                audio_languages: Vec::new(),
                url: src.clone(),
                episode_url: episode_url.to_string(),
                nekomux_url: None,
                referer: format!("{ANIMEWORLD_ORIGIN}/"),
                downloadable: is_mp4,
            });
        }
    }
    out
}

pub fn parse_hls_audio_languages(m3u8: &str) -> Vec<String> {
    let mut langs = Vec::new();
    for line in m3u8.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with("#EXT-X-MEDIA:") || !trimmed.contains("TYPE=AUDIO") {
            continue;
        }
        let name = extract_m3u8_attr(trimmed, "NAME");
        let code = extract_m3u8_attr(trimmed, "LANGUAGE");
        let display = match (name, code) {
            (Some(n), _) if !n.trim().is_empty() => {
                // Clean labels like "Hindi (hi)" or "Hindi"
                n.split('(').next().unwrap_or(&n).trim().to_string()
            }
            (_, Some(c)) if !c.trim().is_empty() => language_display_name(&c, None),
            _ => continue,
        };
        if !display.is_empty() && !langs.iter().any(|l: &String| l.eq_ignore_ascii_case(&display)) {
            langs.push(display);
        }
    }
    langs
}

fn extract_m3u8_attr(line: &str, key: &str) -> Option<String> {
    let pattern = format!("{key}=\"");
    let start = line.find(&pattern)? + pattern.len();
    let rest = &line[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn language_display_name(code: &str, provided: Option<&str>) -> String {
    if let Some(lbl) = provided.map(str::trim).filter(|s| !s.is_empty()) {
        return lbl.to_string();
    }
    match code.trim().to_ascii_lowercase().as_str() {
        "hi" | "hin" => "Hindi".to_string(),
        "ta" | "tam" => "Tamil".to_string(),
        "te" | "tel" => "Telugu".to_string(),
        "bn" | "ben" => "Bengali".to_string(),
        "ml" | "mal" => "Malayalam".to_string(),
        "kn" | "kan" => "Kannada".to_string(),
        "en" | "eng" => "English".to_string(),
        "ja" | "jpn" => "Japanese".to_string(),
        other if !other.is_empty() => other.to_ascii_uppercase(),
        _ => "Default Audio".to_string(),
    }
}

pub fn make_url_subject_id(url: &str) -> String {
    url.trim_end_matches('/').to_string()
}

pub fn current_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_archive_cards_and_next_link() {
        let html = r#"
        <div class="listupd">
          <article class="bs">
            <div class="bsx">
              <a href="https://watchanimeworld.ro/solo-leveling/" title="Solo Leveling">
                <div class="limit">
                  <div class="typez TV">TV</div>
                  <div class="epx">Ep 2x6</div>
                  <img data-src="//i1.wp.com/watchanimeworld.ro/poster.jpg" src="data:image/gif;base64,R0lG" />
                </div>
                <div class="tt">Solo Leveling <h2>Season 2 Ep 6</h2></div>
              </a>
            </div>
          </article>
        </div>
        <div class="hpage"><a class="r" href="https://watchanimeworld.ro/language/hindi/page/2/">Next</a></div>
        "#;
        let (items, has_next) = parse_archive_page(html);
        assert!(has_next);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Solo Leveling");
        assert_eq!(items[0].badge.as_deref(), Some("Ep 2x6"));
        assert_eq!(
            items[0].poster_url.as_deref(),
            Some("https://i1.wp.com/watchanimeworld.ro/poster.jpg")
        );
        assert!(!items[0].is_movie);
    }

    #[test]
    fn parses_details_seasons_and_episodes_sorted() {
        let html = r##"
        <h1 class="entry-title">Doraemon</h1>
        <div class="thumb"><img src="https://watchanimeworld.ro/doraemon.jpg" /></div>
        <div class="entry-content"><p>Classic robot cat.</p></div>
        <div class="genxed"><a href="#">Comedy</a><a href="#">Sci-Fi</a></div>
        <div class="spe">
          <span><b>Released:</b> 2005</span>
          <span><b>Type:</b> TV</span>
          <span><b>Network:</b> <a href="https://watchanimeworld.ro/network/disney/">Disney</a></span>
          <span><b>Language:</b> <a href="https://watchanimeworld.ro/language/hindi/">Hindi</a></span>
        </div>
        <div class="eplister"><ul>
          <li><a href="https://watchanimeworld.ro/doraemon-2x5/"><div class="epl-num">2x5</div><div class="epl-title">Episode 5</div></a></li>
          <li><a href="https://watchanimeworld.ro/doraemon-1x1/"><div class="epl-num">1x1</div><div class="epl-title">Episode 1</div></a></li>
        </ul></div>
        "##;
        let details = parse_details_html(html, "https://watchanimeworld.ro/doraemon/");
        assert_eq!(details.title, "Doraemon");
        assert_eq!(details.year.as_deref(), Some("2005"));
        assert_eq!(details.genres, vec!["Comedy", "Sci-Fi"]);
        assert_eq!(details.languages, vec!["Hindi"]);
        assert!(details.is_series);
        assert_eq!(details.seasons.len(), 2);
        assert_eq!(details.seasons[0].season_number, 1);
        assert_eq!(details.seasons[1].season_number, 2);
        assert_eq!(details.seasons[1].episodes[0].episode, 5);
    }

    #[test]
    fn extracts_parent_breadcrumb_and_base64_mirrors() {
        let b64 = base64::engine::general_purpose::STANDARD
            .encode(r#"<iframe src="https://player.nekomux.com/episode/abc123"></iframe>"#);
        let html = format!(
            r#"
            <div class="breadcrumb">
              <span itemprop="itemListElement"><a itemprop="item" href="https://watchanimeworld.ro/"><span itemprop="name">Home</span></a><meta itemprop="position" content="1" /></span>
              <span itemprop="itemListElement"><a itemprop="item" href="https://watchanimeworld.ro/solo-leveling/"><span itemprop="name">Solo Leveling</span></a><meta itemprop="position" content="2" /></span>
            </div>
            <div id="pembed"><iframe src="https://player.nekomux.com/episode/abc123"></iframe></div>
            <select class="mirror">
              <option value="{b64}">Nekomux Player</option>
            </select>
            "#
        );
        assert!(is_episode_page_without_eplister(&html));
        assert_eq!(
            extract_parent_series_url(&html).as_deref(),
            Some("https://watchanimeworld.ro/solo-leveling/")
        );
        let mirrors = extract_mirror_iframes(&html);
        assert_eq!(mirrors.len(), 1);
        assert_eq!(mirrors[0].1, "https://player.nekomux.com/episode/abc123");
    }

    #[test]
    fn extracts_hls_audio_languages() {
        let m3u8 = r#"#EXTM3U
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="Hindi",LANGUAGE="hi",URI="a_hi.m3u8"
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="Tamil (ta)",LANGUAGE="ta",URI="a_ta.m3u8"
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="Hindi",LANGUAGE="hi",URI="a_hi2.m3u8"
"#;
        let langs = parse_hls_audio_languages(m3u8);
        assert_eq!(langs, vec!["Hindi", "Tamil"]);
    }
}
