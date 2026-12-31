/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2026
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

//! Whether a request was sent by a page of this instance's own origin.
//!
//! The session cookie is `SameSite=Lax`, which a browser attaches to every request from a
//! *same-site* page: any sibling host under the same registrable domain (every
//! `*.windmill.dev` host for a `<name>.windmill.dev` instance, every `*.corp.com` host for
//! `windmill.corp.com`), forms and top-level GETs alike. The cookie is therefore only treated
//! as the caller's intent on requests from the instance's own origin, a bookmark or a typed
//! URL, or a non-browser client (which sends no Fetch Metadata, or `Sec-Fetch-Mode` alone).

use http::{header, HeaderMap, Uri};
use url::Url;

/// Hosts, besides the instance's own, whose pages may send requests that authenticate with
/// the session cookie. `*` accepts every site.
pub const TRUSTED_ORIGINS_ENV: &str = "SESSION_COOKIE_TRUSTED_ORIGINS";

lazy_static::lazy_static! {
    static ref TRUSTED_ORIGINS: TrustedOrigins = TrustedOrigins::parse(
        &std::env::var(TRUSTED_ORIGINS_ENV).unwrap_or_default()
    );
}

#[derive(Debug, Default)]
pub struct TrustedOrigins {
    any: bool,
    hosts: Vec<String>,
}

impl TrustedOrigins {
    /// A comma-separated list of hosts or origins (`dash.corp.com`, `https://dash.corp.com`).
    pub fn parse(value: &str) -> Self {
        let mut trusted = TrustedOrigins::default();
        for entry in value.split(',').map(str::trim).filter(|e| !e.is_empty()) {
            if entry == "*" {
                trusted.any = true;
            } else if let Some(host) = Url::parse(entry)
                .ok()
                .and_then(|u| u.host_str().map(str::to_owned))
                .or_else(|| host_of(entry))
            {
                trusted.hosts.push(host);
            } else {
                tracing::warn!("{TRUSTED_ORIGINS_ENV}: ignoring {entry:?}, not a host or origin");
            }
        }
        trusted
    }

    fn allows(&self, host: &str) -> bool {
        self.hosts.iter().any(|h| h.eq_ignore_ascii_case(host))
    }
}

/// Why a request is taken to come from a page of another origin.
#[derive(Debug)]
pub enum Foreign {
    /// `Sec-Fetch-Site` says so (`same-site`, `cross-site`, or a value this code does not know).
    Declared(String),
    /// No `Sec-Fetch-Site`; `Origin` names another host, or an opaque origin (`null`).
    Origin { origin: String, instance_hosts: Vec<String> },
    /// No `Sec-Fetch-Site` and no `Origin`; `Referer` names another host.
    Referer { referer: String, instance_hosts: Vec<String> },
}

impl Foreign {
    /// Logged when a request is refused. The `Origin`/`Referer` legs compare against the hosts
    /// the backend can see, so a proxy that rewrites `Host` without setting
    /// `X-Forwarded-Host`, with `BASE_URL` naming another host, refuses requests that were
    /// same-origin: say so, so it reads as a misconfiguration.
    pub fn log(&self, what: &str) {
        match self {
            Foreign::Declared(site) => {
                tracing::info!(sec_fetch_site = %site, "{what}: the request comes from another site")
            }
            Foreign::Origin { origin: page, instance_hosts }
            | Foreign::Referer { referer: page, instance_hosts } => tracing::warn!(
                page = %page,
                ?instance_hosts,
                "{what}: the page that sent the request is on another host; if it was this \
                 instance, set `X-Forwarded-Host` on the proxy or configure `BASE_URL`"
            ),
        }
    }

    /// What the caller is told when the session cookie of this request is set aside. The
    /// proxy hint is left out when the browser itself declared the page another site.
    pub fn cookie_refusal_message(&self, headers: &HeaderMap) -> String {
        let (page, proxy_hint) = match self {
            Foreign::Origin { origin: page, .. } | Foreign::Referer { referer: page, .. } => {
                (Some(page.clone()), true)
            }
            Foreign::Declared(_) => (
                headers
                    .get(header::ORIGIN)
                    .map(|o| String::from_utf8_lossy(o.as_bytes()).into_owned())
                    .or_else(|| header_url_host(headers, header::REFERER)),
                false,
            ),
        };
        let from = page.map(|p| format!(" ({p})")).unwrap_or_default();
        let hint = if proxy_hint {
            " If that page is this instance, set BASE_URL to the address you browse or have the \
             proxy send X-Forwarded-Host."
        } else {
            ""
        };
        format!(
            "This request came from a page on another host{from}; the session cookie is only \
             accepted from this instance's own pages.{hint} {TRUSTED_ORIGINS_HINT} From scripts, \
             send a token in the Authorization header."
        )
    }
}

/// The Fetch Metadata of a request refused by [`intent_refusal`], for the error and the log.
#[derive(Debug, PartialEq)]
pub struct FetchMetadata {
    pub dest: String,
    pub mode: String,
    pub user: String,
}

/// `None` when the request's Fetch Metadata shows a request the user or the application chose:
/// - a script's `fetch`, XHR or `EventSource` ([`is_script_request`]);
/// - a top-level navigation (destination `document`, mode `navigate`) the user made: a link
///   clicked or a URL typed (`Sec-Fetch-User: ?1`), or one the browser itself started
///   (`Sec-Fetch-Site: none`: a bookmark, the address bar, a link from another application).
///
/// Everything else is refused: images, frames, embeds, stylesheets, scripts, and navigations a
/// page made without the user. A request with neither `Sec-Fetch-Dest` nor `Sec-Fetch-Mode` is
/// not refused: browsers send them only to potentially trustworthy URLs (so never on plain
/// http), and most non-browser clients send neither.
pub fn intent_refusal(headers: &HeaderMap) -> Option<FetchMetadata> {
    let value = |name: &str| {
        headers
            .get(name)
            .map(|v| String::from_utf8_lossy(v.as_bytes()).to_ascii_lowercase())
    };
    let (dest, mode) = (value("sec-fetch-dest"), value("sec-fetch-mode"));
    if dest.is_none() && mode.is_none() {
        return None;
    }
    let script = is_script_request(dest.as_deref(), mode.as_deref());
    let (dest, mode) = (dest.unwrap_or_default(), mode.unwrap_or_default());
    let user = value("sec-fetch-user").unwrap_or_default();
    let deliberate = script
        || match (dest.as_str(), mode.as_str()) {
            ("document", "navigate") => {
                user == "?1" || value("sec-fetch-site").as_deref() == Some("none")
            }
            _ => false,
        };
    (!deliberate).then_some(FetchMetadata { dest, mode, user })
}

/// Whether Fetch Metadata shows a script's `fetch`, XHR or `EventSource`: mode `cors` or
/// `same-origin` (a `no-cors` fetch is what a page uses to fire a request it cannot read), with
/// destination `empty` or no `Sec-Fetch-Dest` at all. A browser sends the two headers together,
/// so a mode alone comes from a non-browser client: Node's `fetch` sends `Sec-Fetch-Mode: cors`
/// and no destination, and installed CLIs run on Node.
fn is_script_request(dest: Option<&str>, mode: Option<&str>) -> bool {
    matches!(dest, None | Some("empty")) && matches!(mode, Some("cors" | "same-origin"))
}

/// `None` when the request's Fetch Metadata shows a request made by a script of the page
/// ([`is_script_request`]). This is the only kind of browser request that may start a run on
/// the session cookie: a navigation (a link followed, a form submitted, a URL typed) is content
/// or the user asking, and is answered with a page that names the run instead. A request with
/// neither `Sec-Fetch-Dest` nor `Sec-Fetch-Mode` is not refused, as in [`intent_refusal`].
pub fn script_request_refusal(headers: &HeaderMap) -> Option<FetchMetadata> {
    let value = |name: &str| {
        headers
            .get(name)
            .map(|v| String::from_utf8_lossy(v.as_bytes()).to_ascii_lowercase())
    };
    let (dest, mode) = (value("sec-fetch-dest"), value("sec-fetch-mode"));
    if dest.is_none() && mode.is_none() {
        return None;
    }
    let script = is_script_request(dest.as_deref(), mode.as_deref());
    let (dest, mode) = (dest.unwrap_or_default(), mode.unwrap_or_default());
    (!script).then(|| FetchMetadata {
        dest,
        mode,
        user: value("sec-fetch-user").unwrap_or_default(),
    })
}

/// Whether a request path starts a job: under `/w/<workspace>/jobs/`, a `run`,
/// `run_wait_result`, `run_and_stream`, `run_inline`, `restart` or `add_batch_jobs` route. The
/// path may or may not carry the `/api` prefix.
pub fn is_job_start_path(path: &str) -> bool {
    let path = path.strip_prefix("/api").unwrap_or(path);
    let w: Vec<&str> = path.split('/').skip(1).take(4).collect();
    w.len() == 4
        && w[0] == "w"
        && w[2] == "jobs"
        && matches!(
            w[3],
            "run"
                | "run_wait_result"
                | "run_and_stream"
                | "run_inline"
                | "restart"
                | "add_batch_jobs"
        )
}

/// Why the session cookie may not start a job on this request.
#[derive(Debug)]
pub enum JobCookieRefusal {
    /// From a page of another site.
    Foreign(Foreign),
    /// Not sent by a script of the page ([`script_request_refusal`]).
    NotScript(FetchMetadata),
    /// Without Fetch Metadata, a body that is not JSON: a form sends `text/plain`, url-encoded
    /// and multipart bodies without any script, and only the body type tells it apart there.
    BodyType(String),
}

/// Whether a request that would start a job may not use the session cookie. The caller
/// decides that the request is one that starts a job and carries the cookie.
pub fn job_cookie_refusal(
    method: &http::Method,
    headers: &HeaderMap,
    uri: &Uri,
) -> Option<JobCookieRefusal> {
    if let Some(foreign) = foreign_request(headers, uri) {
        return Some(JobCookieRefusal::Foreign(foreign));
    }
    if let Some(metadata) = script_request_refusal(headers) {
        return Some(JobCookieRefusal::NotScript(metadata));
    }
    // With Fetch Metadata, `script_request_refusal` has already told a form from a script.
    let has_fetch_metadata =
        headers.contains_key("sec-fetch-dest") || headers.contains_key("sec-fetch-mode");
    if method != http::Method::GET && !has_fetch_metadata {
        if let Some(content_type) = headers.get(header::CONTENT_TYPE) {
            let content_type = String::from_utf8_lossy(content_type.as_bytes()).into_owned();
            let media = content_type
                .split(';')
                .next()
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            if media != "application/json" && !media.ends_with("+json") {
                return Some(JobCookieRefusal::BodyType(content_type));
            }
        }
    }
    None
}

/// Whether a request the session cookie may not act on authenticates on its own `token` query
/// parameter instead: a GET from another site or sent without the user or a script choosing
/// it, and any request starting a job that [`job_cookie_refusal`] refuses. The viewer's
/// session is then never used, and a junk `token` fails to authenticate rather than falling
/// back to the cookie, so an embedded or shared `?token=` URL keeps working for a signed-in
/// viewer.
pub fn query_token_outranks_cookie(method: &http::Method, headers: &HeaderMap, uri: &Uri) -> bool {
    has_query_token(uri)
        && ((method == http::Method::GET
            && (intent_refusal(headers).is_some() || foreign_request(headers, uri).is_some()))
            || (is_job_start_path(uri.path())
                && method != http::Method::OPTIONS
                && job_cookie_refusal(method, headers, uri).is_some()))
}

/// Whether the request carries a non-empty `token` query parameter.
pub fn has_query_token(uri: &Uri) -> bool {
    uri.query().is_some_and(|q| {
        url::form_urlencoded::parse(q.as_bytes()).any(|(k, v)| k == "token" && !v.is_empty())
    })
}

/// How to let pages of another site use the session cookie.
pub const TRUSTED_ORIGINS_HINT: &str =
    "To allow another site, add it to SESSION_COOKIE_TRUSTED_ORIGINS (comma-separated).";

/// [`foreign_signal`] against the configured `BASE_URL` and trusted origins.
pub fn foreign_request(headers: &HeaderMap, uri: &Uri) -> Option<Foreign> {
    foreign_signal(
        headers,
        uri,
        windmill_common::BASE_URL.load().as_str(),
        &TRUSTED_ORIGINS,
    )
}

/// `Sec-Fetch-Site` decides when present: only `same-origin` and `none` (a bookmark, a typed
/// URL) are this instance's own. Fetch Metadata rides only on potentially trustworthy URLs, so
/// a plain-http instance (and Safari before 16.4) never gets it; then `Origin`, which a
/// browser sends on every non-GET request, must name an instance host, and failing that
/// `Referer`, the only thing a top-level GET navigation carries. A request with none of them
/// is not from a browser page and is not refused.
///
/// The `Referer` leg is weak: `strict-origin-when-cross-origin` drops it on an https-to-http
/// downgrade, so an https page pointing at a plain-http instance sends neither header there.
pub fn foreign_signal(
    headers: &HeaderMap,
    uri: &Uri,
    base_url: &str,
    trusted: &TrustedOrigins,
) -> Option<Foreign> {
    if trusted.any {
        return None;
    }
    let page_host = || {
        header_url_host(headers, header::ORIGIN)
            .or_else(|| header_url_host(headers, header::REFERER))
    };
    if let Some(site) = headers.get("sec-fetch-site") {
        let site = String::from_utf8_lossy(site.as_bytes()).to_ascii_lowercase();
        if site == "same-origin" || site == "none" {
            return None;
        }
        if !trusted.hosts.is_empty() && page_host().is_some_and(|h| trusted.allows(&h)) {
            return None;
        }
        return Some(Foreign::Declared(site));
    }
    let is_ours = |host: &str| {
        trusted.allows(host)
            || instance_hosts(headers, uri, base_url).any(|h| h.eq_ignore_ascii_case(host))
    };
    if let Some(origin) = headers.get(header::ORIGIN) {
        if header_url_host(headers, header::ORIGIN).is_some_and(|h| is_ours(&h)) {
            return None;
        }
        return Some(Foreign::Origin {
            origin: String::from_utf8_lossy(origin.as_bytes()).into_owned(),
            instance_hosts: instance_hosts(headers, uri, base_url).collect(),
        });
    }
    let referer = header_url_host(headers, header::REFERER)?;
    (!is_ours(&referer)).then(|| Foreign::Referer {
        referer,
        instance_hosts: instance_hosts(headers, uri, base_url).collect(),
    })
}

/// Every host a same-origin request can name. `Host` alone is not enough: a reverse proxy that
/// forwards without preserving it (nginx `proxy_pass` with no `proxy_set_header Host $host`)
/// hands the backend the upstream's name. A browser page cannot set any of these on a request
/// that carries the cookie (a custom header needs a CORS preflight no route grants with
/// credentials), and `BASE_URL` is instance config. Ports are not compared: the dev frontend
/// and the API differ only by port.
fn instance_hosts<'a>(
    headers: &'a HeaderMap,
    uri: &'a Uri,
    base_url: &'a str,
) -> impl Iterator<Item = String> + 'a {
    [
        uri.host()
            .map(str::to_owned)
            .or_else(|| header_host(headers, header::HOST)),
        header_host(headers, "x-forwarded-host"),
        Url::parse(base_url)
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned)),
    ]
    .into_iter()
    .flatten()
}

fn header_url_host(headers: &HeaderMap, name: header::HeaderName) -> Option<String> {
    let value = headers.get(name)?.to_str().ok()?;
    Url::parse(value).ok()?.host_str().map(str::to_owned)
}

fn header_host(headers: &HeaderMap, name: impl header::AsHeaderName) -> Option<String> {
    host_of(headers.get(name)?.to_str().ok()?)
}

/// The host in a `Host`-shaped header value: `host[:port]`, where `host` may be a bracketed
/// IPv6 literal, and where a chain of proxies appends to `X-Forwarded-Host` so only the first
/// entry is the one the browser addressed.
pub fn host_of(value: &str) -> Option<String> {
    let host = value.split(',').next()?.trim();
    Url::parse(&format!("http://{host}"))
        .ok()?
        .host_str()
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "https://windmill.example";

    fn signal_with(headers: &[(&str, &str)], trusted: &TrustedOrigins) -> Option<Foreign> {
        let mut map = HeaderMap::new();
        for (name, value) in headers {
            map.append(
                header::HeaderName::from_bytes(name.as_bytes()).unwrap(),
                value.parse().unwrap(),
            );
        }
        foreign_signal(
            &map,
            &Uri::from_static("/api/w/ws/jobs/run/p/f"),
            BASE,
            trusted,
        )
    }

    fn signal(headers: &[(&str, &str)]) -> Option<Foreign> {
        signal_with(headers, &TrustedOrigins::default())
    }

    #[test]
    fn sec_fetch_site_decides_when_present() {
        for site in ["same-origin", "none", "Same-Origin"] {
            assert!(signal(&[("sec-fetch-site", site)]).is_none(), "{site}");
        }
        for site in ["same-site", "cross-site", "unknown"] {
            assert!(
                matches!(
                    signal(&[("sec-fetch-site", site)]),
                    Some(Foreign::Declared(_))
                ),
                "{site}"
            );
        }
        // An `Origin` naming the instance does not outvote the browser's own verdict.
        assert!(signal(&[
            ("sec-fetch-site", "same-site"),
            ("host", "windmill.example"),
            ("origin", "https://windmill.example"),
        ])
        .is_some());
        // Nor does a foreign `Referer` outvote `same-origin`.
        assert!(signal(&[
            ("sec-fetch-site", "same-origin"),
            ("host", "windmill.example"),
            ("referer", "https://other.example/page"),
        ])
        .is_none());
    }

    #[test]
    fn origin_then_referer_stand_in_when_sec_fetch_site_is_absent() {
        let host = ("host", "windmill-server.internal:8000");
        assert!(signal(&[host, ("origin", "http://windmill.example")]).is_none());
        assert!(signal(&[
            ("host", "windmill.example:8000"),
            ("origin", "http://windmill.example:3000")
        ])
        .is_none());
        assert!(signal(&[
            host,
            ("x-forwarded-host", "alias.example, proxy.internal"),
            ("origin", "http://alias.example")
        ])
        .is_none());
        assert!(matches!(
            signal(&[host, ("origin", "http://hub.example")]),
            Some(Foreign::Origin { .. })
        ));
        assert!(matches!(
            signal(&[host, ("origin", "null")]),
            Some(Foreign::Origin { .. })
        ));
        // `Origin` outranks `Referer`.
        assert!(signal(&[
            host,
            ("origin", "http://hub.example"),
            ("referer", "http://windmill.example/")
        ])
        .is_some());
        assert!(signal(&[host, ("referer", "http://windmill.example/apps")]).is_none());
        assert!(matches!(
            signal(&[host, ("referer", "http://hub.example/x")]),
            Some(Foreign::Referer { .. })
        ));
        // No browser page named: a script, the CLI, a server-side webhook caller.
        assert!(signal(&[host]).is_none());
    }

    #[test]
    fn trusted_origins_admit_named_sites() {
        let trusted = TrustedOrigins::parse(" https://dash.example , tools.example:8443 ,");
        let from =
            |site, origin| signal_with(&[("sec-fetch-site", site), ("origin", origin)], &trusted);
        assert!(from("same-site", "https://dash.example").is_none());
        assert!(from("same-site", "https://tools.example").is_none());
        assert!(from("same-site", "https://hub.example").is_some());
        // A top-level navigation has no `Origin`; the `Referer` names the page.
        assert!(signal_with(
            &[
                ("sec-fetch-site", "same-site"),
                ("referer", "https://dash.example/p")
            ],
            &trusted
        )
        .is_none());
        assert!(signal_with(&[("origin", "https://dash.example")], &trusted).is_none());
        let any = TrustedOrigins::parse("*");
        assert!(signal_with(&[("sec-fetch-site", "cross-site")], &any).is_none());
    }

    #[test]
    fn host_of_strips_port_brackets_and_proxy_chain() {
        assert_eq!(
            host_of("windmill.example:8000"),
            Some("windmill.example".into())
        );
        assert_eq!(host_of("[::1]:8000"), Some("[::1]".into()));
        assert_eq!(
            host_of("windmill.example, proxy.internal"),
            Some("windmill.example".into())
        );
        assert_eq!(host_of(""), None);
        assert_eq!(host_of("not a host"), None);
    }
}

#[cfg(test)]
mod fetch_metadata_tests {
    use super::*;

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(*k, v.parse().unwrap());
        }
        h
    }

    #[test]
    fn requests_the_user_or_a_script_made_are_accepted() {
        for pairs in [
            &[][..],
            &[("sec-fetch-site", "same-origin")][..],
            &[("sec-fetch-dest", "empty"), ("sec-fetch-mode", "cors")][..],
            &[
                ("sec-fetch-dest", "empty"),
                ("sec-fetch-mode", "same-origin"),
            ][..],
            &[
                ("sec-fetch-dest", "document"),
                ("sec-fetch-mode", "navigate"),
                ("sec-fetch-user", "?1"),
            ][..],
            &[
                ("sec-fetch-dest", "document"),
                ("sec-fetch-mode", "navigate"),
                ("sec-fetch-site", "none"),
            ][..],
        ] {
            assert_eq!(intent_refusal(&headers(pairs)), None, "{pairs:?}");
        }
    }

    #[test]
    fn subresources_and_unprompted_navigations_are_refused() {
        for pairs in [
            &[("sec-fetch-dest", "image"), ("sec-fetch-mode", "no-cors")][..],
            &[
                ("sec-fetch-dest", "iframe"),
                ("sec-fetch-mode", "navigate"),
                ("sec-fetch-user", "?1"),
            ][..],
            &[("sec-fetch-dest", "empty"), ("sec-fetch-mode", "no-cors")][..],
            &[
                ("sec-fetch-dest", "document"),
                ("sec-fetch-mode", "navigate"),
                ("sec-fetch-site", "same-origin"),
            ][..],
            &[("sec-fetch-mode", "navigate")][..],
        ] {
            assert!(intent_refusal(&headers(pairs)).is_some(), "{pairs:?}");
        }
    }

    #[test]
    fn job_start_paths_are_recognised() {
        for path in [
            "/api/w/ws/jobs/run/p/u/a/b",
            "/w/ws/jobs/run/preview",
            "/api/w/ws/jobs/run/dynamic_select",
            "/api/w/ws/jobs/run_wait_result/f/f/x/y",
            "/api/w/ws/jobs/run_and_stream/h/abc",
            "/api/w/ws/jobs/run_inline/preview",
            "/api/w/ws/jobs/restart/f/1",
            "/api/w/ws/jobs/add_batch_jobs/3",
        ] {
            assert!(is_job_start_path(path), "{path}");
        }
        for path in [
            "/api/w/ws/jobs/list",
            "/api/w/ws/jobs/completed/get/1",
            "/api/w/ws/jobs_u/resume/1/0/s",
            "/api/w/ws/scripts/get/p/w/x/jobs/run",
        ] {
            assert!(!is_job_start_path(path), "{path}");
        }
    }

    #[test]
    fn jobs_take_script_bodies_and_json_without_fetch_metadata() {
        let uri: Uri = "/api/w/ws/jobs/run/p/u/a/b".parse().unwrap();
        let post = http::Method::POST;
        let script = [("sec-fetch-dest", "empty"), ("sec-fetch-mode", "cors")];
        for ct in [
            "application/json",
            "application/json; charset=utf-8",
            "application/cloudevents+json",
            "text/plain",
            "application/x-www-form-urlencoded",
        ] {
            let h = headers(&[script[0], script[1], ("content-type", ct)]);
            assert!(job_cookie_refusal(&post, &h, &uri).is_none(), "{ct}");
            let h = headers(&[("content-type", "application/json")]);
            assert!(job_cookie_refusal(&post, &h, &uri).is_none());
        }
        assert!(job_cookie_refusal(&post, &headers(&script), &uri).is_none());
        assert!(job_cookie_refusal(&post, &headers(&[]), &uri).is_none());
        // Node's `fetch` sends a mode and no destination.
        let node = headers(&[("sec-fetch-mode", "cors")]);
        assert!(job_cookie_refusal(&post, &node, &uri).is_none());
        assert!(matches!(
            job_cookie_refusal(&post, &headers(&[("sec-fetch-mode", "no-cors")]), &uri),
            Some(JobCookieRefusal::NotScript(_))
        ));
        for ct in [
            "text/plain",
            "application/x-www-form-urlencoded",
            "multipart/form-data; boundary=x",
        ] {
            assert!(
                matches!(
                    job_cookie_refusal(&post, &headers(&[("content-type", ct)]), &uri),
                    Some(JobCookieRefusal::BodyType(_))
                ),
                "{ct}"
            );
        }
        // A page load is the user or the page's content asking, not the application.
        for pairs in [
            &[
                ("sec-fetch-dest", "document"),
                ("sec-fetch-mode", "navigate"),
                ("sec-fetch-user", "?1"),
            ][..],
            &[
                ("sec-fetch-dest", "document"),
                ("sec-fetch-mode", "navigate"),
                ("sec-fetch-site", "none"),
            ][..],
            &[("sec-fetch-dest", "iframe"), ("sec-fetch-mode", "navigate")][..],
            &[("sec-fetch-dest", "empty"), ("sec-fetch-mode", "no-cors")][..],
        ] {
            assert!(
                matches!(
                    job_cookie_refusal(&http::Method::GET, &headers(pairs), &uri),
                    Some(JobCookieRefusal::NotScript(_))
                ),
                "{pairs:?}"
            );
        }
    }

    #[test]
    fn query_token_outranks_the_cookie_only_where_the_cookie_may_not_act() {
        let image = &[
            ("sec-fetch-site", "same-origin"),
            ("sec-fetch-dest", "image"),
            ("sec-fetch-mode", "no-cors"),
        ][..];
        let script = &[
            ("sec-fetch-site", "same-origin"),
            ("sec-fetch-dest", "empty"),
            ("sec-fetch-mode", "cors"),
        ][..];
        let get = http::Method::GET;
        let with = |q: &str| {
            format!("/api/w/x/jobs/run_wait_result/p/u/a/b{q}")
                .parse::<Uri>()
                .unwrap()
        };
        assert!(query_token_outranks_cookie(
            &get,
            &headers(image),
            &with("?token=t")
        ));
        assert!(query_token_outranks_cookie(
            &get,
            &headers(&[("sec-fetch-site", "cross-site")]),
            &with("?a=1&token=t")
        ));
        assert!(!query_token_outranks_cookie(
            &get,
            &headers(image),
            &with("")
        ));
        assert!(!query_token_outranks_cookie(
            &get,
            &headers(image),
            &with("?token=")
        ));
        assert!(!query_token_outranks_cookie(
            &get,
            &headers(script),
            &with("?token=t")
        ));
        assert!(!query_token_outranks_cookie(
            &get,
            &headers(&[]),
            &with("?token=t")
        ));
        // A POST starting a job that the cookie may not start uses its own token; any other
        // POST keeps the cookie.
        assert!(query_token_outranks_cookie(
            &http::Method::POST,
            &headers(image),
            &with("?token=t")
        ));
        assert!(!query_token_outranks_cookie(
            &http::Method::POST,
            &headers(image),
            &"/api/w/x/scripts/create?token=t".parse::<Uri>().unwrap()
        ));
    }
}
