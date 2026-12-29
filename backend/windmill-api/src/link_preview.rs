//! Title and description of a public web page, for the chat's link hover card.

use std::time::{Duration, Instant};

use axum::{routing::post, Json, Router};
use futures::StreamExt;
use quick_cache::sync::Cache;
use regex::Regex;
use serde::{Deserialize, Serialize};
use windmill_common::error::{Error, JsonResult};

use crate::db::ApiAuthed;

const MAX_URL_LEN: usize = 2048;
const MAX_REDIRECTS: usize = 3;
/// For all hops together, their DNS resolution included.
const FETCH_TIMEOUT: Duration = Duration::from_secs(8);
/// `<head>` is all that is read; a page whose head runs past this has no preview.
const MAX_BODY_BYTES: usize = 512 * 1024;
const CACHE_TTL: Duration = Duration::from_secs(60 * 60);
/// A failed fetch (timeout, DNS, 5xx) may be transient, and the cache is shared instance-wide.
const FAILURE_CACHE_TTL: Duration = Duration::from_secs(60);
const MAX_TITLE_CHARS: usize = 200;
const MAX_DESCRIPTION_CHARS: usize = 400;

lazy_static::lazy_static! {
    /// The preview and when it expires.
    static ref PREVIEWS: Cache<String, (LinkPreview, Instant)> = Cache::new(2000);
    static ref META_TAG: Regex = Regex::new(r"(?is)<meta\s[^>]*>").unwrap();
    static ref ATTR: Regex =
        Regex::new(r#"(?s)([a-zA-Z_:][-a-zA-Z0-9_:.]*)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'>]+))"#)
            .unwrap();
    static ref TITLE_TAG: Regex = Regex::new(r"(?is)<title[^>]*>(.*?)</title>").unwrap();
    static ref NUMERIC_ENTITY: Regex = Regex::new(r"&#(x[0-9a-fA-F]+|[0-9]+);").unwrap();
}

#[derive(Deserialize)]
struct LinkPreviewRequest {
    url: String,
}

#[derive(Serialize, Clone, Default)]
struct LinkPreview {
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    site_name: Option<String>,
}

pub fn workspaced_service() -> Router {
    Router::new().route("/", post(link_preview))
}

/// A page that cannot be previewed (not HTML, an error status, a private address after a
/// redirect) answers an empty preview rather than an error: the card then shows the URL alone.
/// The URL can carry a credential (presigned link, meeting password), so it travels in the body
/// and is never logged: request logs record the query string.
async fn link_preview(
    _authed: ApiAuthed,
    Json(LinkPreviewRequest { url }): Json<LinkPreviewRequest>,
) -> JsonResult<LinkPreview> {
    let url = url.trim();
    if url.len() > MAX_URL_LEN {
        return Err(Error::BadRequest(format!(
            "The URL is longer than {MAX_URL_LEN} bytes"
        )));
    }
    let parsed = reqwest::Url::parse(url)
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https"))
        .ok_or_else(|| Error::BadRequest("The URL must be an http(s) URL".to_string()))?;
    let key = parsed.to_string();
    if let Some((preview, expires)) = PREVIEWS.get(&key) {
        if Instant::now() < expires {
            return Ok(Json(preview));
        }
    }
    let host = parsed.host_str().unwrap_or_default().to_string();
    let fetched = tokio::time::timeout(FETCH_TIMEOUT, fetch_head(parsed))
        .await
        .unwrap_or_else(|_| Err(Error::BadRequest("timed out".to_string())));
    let (preview, ttl) = match fetched {
        Ok(Some(head)) => (parse_preview(&head), CACHE_TTL),
        Ok(None) => (LinkPreview::default(), CACHE_TTL),
        Err(e) => {
            tracing::debug!("link preview of a page on {host} failed: {e}");
            (LinkPreview::default(), FAILURE_CACHE_TTL)
        }
    };
    PREVIEWS.insert(key, (preview.clone(), Instant::now() + ttl));
    Ok(Json(preview))
}

/// The page's HTML up to `</head>`, or None when it is not an HTML page. Every hop is
/// validated against private addresses and its connect pinned to the validated addresses,
/// which is why redirects are followed here rather than by reqwest.
async fn fetch_head(mut url: reqwest::Url) -> Result<Option<String>, Error> {
    for _ in 0..=MAX_REDIRECTS {
        let client = windmill_common::ssrf::validate_url_for_ssrf(url.as_str())
            .await?
            .apply_dns_pinning(windmill_common::utils::configure_client(
                reqwest::ClientBuilder::new(),
            ))
            .user_agent("Mozilla/5.0 (compatible; WindmillLinkPreview/1.0)")
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(5))
            .build()
            .map_err(|e| Error::internal_err(format!("building link preview client: {e}")))?;
        let resp = client
            .get(url.clone())
            .header(reqwest::header::ACCEPT, "text/html,application/xhtml+xml")
            .send()
            .await
            .map_err(|e| Error::BadRequest(format!("fetching the page: {}", e.without_url())))?;

        if resp.status().is_redirection() {
            let next = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|l| l.to_str().ok())
                .and_then(|l| url.join(l).ok())
                .ok_or_else(|| Error::BadRequest("redirect without a location".to_string()))?;
            url = next;
            continue;
        }
        let status = resp.status();
        if status.is_server_error() || status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(Error::BadRequest(format!("the page answered {status}")));
        }
        if !status.is_success() {
            return Ok(None);
        }
        let is_html = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|c| c.to_str().ok())
            .is_some_and(|c| c.to_ascii_lowercase().contains("html"));
        if !is_html {
            return Ok(None);
        }

        let mut stream = resp.bytes_stream();
        let mut body: Vec<u8> = Vec::new();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk
                .map_err(|e| Error::BadRequest(format!("reading the page: {}", e.without_url())))?;
            // Rescanning the whole buffer per chunk is quadratic under 1-byte chunks.
            let scan_from = body.len().saturating_sub(b"</head>".len() - 1);
            body.extend_from_slice(&chunk);
            if body.len() >= MAX_BODY_BYTES || contains_head_end(&body[scan_from..]) {
                break;
            }
        }
        return Ok(Some(String::from_utf8_lossy(&body).into_owned()));
    }
    Err(Error::BadRequest("too many redirects".to_string()))
}

fn contains_head_end(body: &[u8]) -> bool {
    body.windows(7).any(|w| w.eq_ignore_ascii_case(b"</head>"))
}

fn parse_preview(html: &str) -> LinkPreview {
    let mut og_title = None;
    let mut twitter_title = None;
    let mut og_description = None;
    let mut description = None;
    let mut site_name = None;

    for tag in META_TAG.find_iter(html) {
        let mut name = None;
        let mut content = None;
        for attr in ATTR.captures_iter(tag.as_str()) {
            let value = attr
                .get(2)
                .or_else(|| attr.get(3))
                .or_else(|| attr.get(4))
                .map(|m| m.as_str());
            match attr[1].to_ascii_lowercase().as_str() {
                "property" | "name" => name = value.map(str::to_ascii_lowercase),
                "content" => content = value,
                _ => {}
            }
        }
        let (Some(name), Some(content)) = (name, content) else {
            continue;
        };
        let slot = match name.as_str() {
            "og:title" => &mut og_title,
            "twitter:title" => &mut twitter_title,
            "og:description" => &mut og_description,
            "description" | "twitter:description" => &mut description,
            "og:site_name" => &mut site_name,
            _ => continue,
        };
        if slot.is_none() {
            *slot = Some(content.to_string());
        }
    }

    let title_tag = TITLE_TAG.captures(html).map(|c| c[1].to_string());

    LinkPreview {
        title: clean(og_title.or(twitter_title).or(title_tag), MAX_TITLE_CHARS),
        description: clean(og_description.or(description), MAX_DESCRIPTION_CHARS),
        site_name: clean(site_name, MAX_TITLE_CHARS),
    }
}

fn clean(value: Option<String>, max_chars: usize) -> Option<String> {
    let mut text = decode_entities(&value?);
    // GitHub and GitLab escape their descriptions twice (`&amp;lt;`).
    if ["&lt;", "&gt;", "&amp;", "&quot;", "&#"]
        .iter()
        .any(|e| text.contains(e))
    {
        text = decode_entities(&text);
    }
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return None;
    }
    if text.chars().count() > max_chars {
        let cut: String = text.chars().take(max_chars - 1).collect();
        return Some(format!("{}…", cut.trim_end()));
    }
    Some(text)
}

fn decode_entities(s: &str) -> String {
    let s = NUMERIC_ENTITY.replace_all(s, |c: &regex::Captures| {
        let code = &c[1];
        let n = match code.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok(),
            None => code.parse().ok(),
        };
        n.and_then(char::from_u32)
            .map(String::from)
            .unwrap_or_default()
    });
    s.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_open_graph_and_decodes_entities() {
        let html = r#"<html><head>
            <title>Fallback</title>
            <meta name="description" content="plain">
            <meta content='Rock &amp; roll &#8212; live' property="og:title" />
            <meta property="og:description" content="  spaced
               out  ">
            <meta property="og:site_name" content=GitHub>
        </head>"#;
        let p = parse_preview(html);
        assert_eq!(p.title.as_deref(), Some("Rock & roll — live"));
        assert_eq!(p.description.as_deref(), Some("spaced out"));
        assert_eq!(p.site_name.as_deref(), Some("GitHub"));
    }

    #[test]
    fn falls_back_to_title_tag_and_meta_description() {
        let p = parse_preview("<TITLE>Docs</TITLE><meta name=\"Description\" content=\"About\">");
        assert_eq!(p.title.as_deref(), Some("Docs"));
        assert_eq!(p.description.as_deref(), Some("About"));
        assert!(p.site_name.is_none());
    }
}
