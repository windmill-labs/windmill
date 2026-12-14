/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

use axum::extract::{FromRequestParts, OriginalUri};
use axum::http::{header, request::Parts, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Extension;
use base64::Engine;
use windmill_api_auth::request_site::{self, intent_refusal, FetchMetadata, Foreign};
use windmill_common::error::Error;
use windmill_common::users::COOKIE_NAME;

/// Whether a GET authenticating on the session cookie alone may act. Every GET handler that
/// starts a run calls [`Self::check`] first; the signed approval links call
/// [`Self::check_intent`].
///
/// The cookie is `SameSite=Lax`, so browsers attach it to top-level GET navigations from any
/// site, and to every request from a same-site page (a sibling subdomain). Arguments written
/// `$var:<path>` or `$res:<path>` are resolved as the caller before the job sees them, so such a
/// GET would let any page run a deployed script or flow, or any public Hub script, as the
/// signed-in user with arguments it chose. What counts as another origin is decided by
/// [`request_site::foreign_request`], so `SESSION_COOKIE_TRUSTED_ORIGINS` admits named sites.
///
/// A page of the instance itself also makes the browser send cookie GETs it never chose: an
/// image, a frame or a stylesheet in rendered markdown or in an html result. So the request must
/// also be one the user or the application's script made, as its Fetch Metadata states
/// ([`request_site::intent_refusal`]).
///
/// The cookie is the only ambient credential. A bearer header is explicit, and so is the
/// `token` query parameter the webhook URLs carry — a cross-origin `EventSource` has no other
/// way to authenticate, since it cannot set headers. On a GET this guard would refuse,
/// `extract_token` authenticates on `token=` rather than the cookie
/// ([`request_site::query_token_outranks_cookie`]), so such a request is let through here and a
/// junk `token=` fails to authenticate instead of falling back to the session. Other methods
/// never get here with the cookie: `extract_token` sets it aside on a state-changing request
/// from another origin.
pub struct CrossSiteGetGuard {
    foreign: Option<Foreign>,
    intent: Option<FetchMetadata>,
    /// The page that sent the request, for the log (the request span carries its URI).
    page: Option<String>,
    /// The request's own path and query when the browser loads it as a page, so a refusal can
    /// be a page that offers to run it.
    navigation: Option<String>,
}

impl CrossSiteGetGuard {
    /// For a handler called directly by the server rather than for a browser request.
    pub const SERVER_CALL: Self =
        CrossSiteGetGuard { foreign: None, intent: None, page: None, navigation: None };

    /// Refuses a cookie GET from another site, or one the browser sent as a subresource. A
    /// page load is answered with a page that names the run and offers to start it: its button
    /// is a click on this origin, which this check accepts.
    pub fn check(&self) -> std::result::Result<(), Response> {
        if self.foreign.is_none() && self.intent.is_none() {
            return Ok(());
        }
        if let Some(uri) = &self.navigation {
            tracing::info!("asking to confirm a GET run opened on the session cookie");
            return Err(confirm_run_page(uri));
        }
        if let Some(signal) = &self.foreign {
            signal.log("refusing a GET run on the session cookie");
            return Err(Error::PermissionDenied(format!(
                "a GET request from another site cannot start a run with the session cookie: \
                 authenticate it with a token (a `token` query parameter or the `Authorization` \
                 header), or open the link from the instance itself. {}",
                request_site::TRUSTED_ORIGINS_HINT
            ))
            .into_response());
        }
        self.check_intent().map_err(IntoResponse::into_response)
    }

    /// Refuses only a cookie GET the browser sent as a subresource; a link followed from
    /// another site is accepted.
    pub fn check_intent(&self) -> windmill_common::error::Result<()> {
        let Some(metadata) = &self.intent else {
            return Ok(());
        };
        // A warning, with the page: the browser shows an embedded image's refusal to nobody.
        tracing::warn!(
            page = self.page.as_deref().unwrap_or("unknown"),
            sec_fetch_dest = %metadata.dest,
            sec_fetch_mode = %metadata.mode,
            sec_fetch_user = %metadata.user,
            "refusing a GET on the session cookie that is neither a navigation by the user nor a \
             request from a script; embed it with a `token` query parameter, or load it with \
             `fetch`"
        );
        Err(Error::PermissionDenied(format!(
            "this GET request acts with the session cookie, so it must be opened by the user or \
             sent by a script (`fetch`, `EventSource`), and the browser sent it with \
             Sec-Fetch-Dest `{}` and Sec-Fetch-Mode `{}`. Open the URL directly, send a POST, \
             or authenticate it with a token: a `token` query parameter or the `Authorization` \
             header.",
            metadata.dest, metadata.mode
        )))
    }
}

impl<S: Send + Sync> FromRequestParts<S> for CrossSiteGetGuard {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &S,
    ) -> std::result::Result<Self, Self::Rejection> {
        let pass = Self::SERVER_CALL;
        if parts.method != Method::GET {
            return Ok(pass);
        }
        let foreign = request_site::foreign_request(&parts.headers, &parts.uri);
        let intent = intent_refusal(&parts.headers);
        if foreign.is_none() && intent.is_none() {
            return Ok(pass);
        }

        // The request then authenticates on its own `token`, never on the cookie.
        if request_site::query_token_outranks_cookie(&parts.method, &parts.headers, &parts.uri) {
            return Ok(pass);
        }

        let has_bearer = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("Bearer "));
        if has_bearer {
            return Ok(pass);
        }

        let has_session_cookie =
            Extension::<tower_cookies::Cookies>::from_request_parts(parts, state)
                .await
                .is_ok_and(|Extension(cookies)| cookies.get(COOKIE_NAME).is_some());
        if !has_session_cookie {
            return Ok(pass);
        }
        let is_navigation = |name: &str, value: &str| {
            parts
                .headers
                .get(name)
                .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(value.as_bytes()))
        };
        let navigation = (is_navigation("sec-fetch-dest", "document")
            && is_navigation("sec-fetch-mode", "navigate"))
        .then(|| {
            let uri = parts
                .extensions
                .get::<OriginalUri>()
                .map_or(&parts.uri, |o| &o.0);
            uri.path_and_query()
                .map_or_else(|| uri.path().to_owned(), |pq| pq.as_str().to_owned())
        });
        let page = [header::REFERER, header::ORIGIN]
            .into_iter()
            .find_map(|h| parts.headers.get(h).and_then(|v| v.to_str().ok()))
            .map(str::to_owned);
        Ok(CrossSiteGetGuard { foreign, intent, page, navigation })
    }
}

/// What a run URL starts, in words: `the script u/a/b in workspace w`.
fn describe_run(path: &str) -> String {
    let rest = path.split_once("/api/w/").map_or(path, |(_, r)| r);
    let (workspace, rest) = rest.split_once('/').unwrap_or((rest, ""));
    let rest = rest.strip_prefix("jobs/").unwrap_or(rest);
    let rest = rest
        .strip_prefix("run_wait_result/")
        .or_else(|| rest.strip_prefix("run_and_stream/"))
        .unwrap_or(rest);
    let what = match rest.split_once('/') {
        Some(("p", p)) => format!("the script {p}"),
        Some(("h", h)) => format!("the script with hash {h}"),
        Some(("f", p)) => format!("the flow {p}"),
        Some(("fv", v)) => format!("the flow version {v}"),
        _ => rest.to_string(),
    };
    format!("{what} in workspace {workspace}")
}

/// The arguments a run URL passes, as the run will receive them where they can be read.
fn describe_args(query: &str) -> String {
    let mut lines = vec![];
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        match key.as_ref() {
            "token" => {}
            "payload" => {
                let decoded = base64::engine::general_purpose::STANDARD
                    .decode(value.as_bytes())
                    .ok()
                    .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
                    .and_then(|v| serde_json::to_string_pretty(&v).ok());
                lines.push(decoded.unwrap_or_else(|| format!("payload = {value}")));
            }
            _ => lines.push(format!("{key} = {value}")),
        }
    }
    let mut text = lines.join("\n");
    if text.len() > 4000 {
        let cut = (0..=4000)
            .rev()
            .find(|i| text.is_char_boundary(*i))
            .unwrap_or(0);
        text.truncate(cut);
        text.push_str("\n…");
    }
    text
}

fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// The page a run link opened on the session cookie gets instead of running: what it runs,
/// and a button that opens it again from this origin. It may not be framed, so another page
/// cannot overlay the button.
fn confirm_run_page(uri: &str) -> Response {
    let (path, query) = uri.split_once('?').unwrap_or((uri, ""));
    let args = describe_args(query);
    let args = if args.is_empty() {
        "<p>It passes no arguments.</p>".to_string()
    } else {
        format!(
            "<p>With these arguments:</p><pre>{}</pre>",
            escape_html(&args)
        )
    };
    let body = format!(
        r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Run from link</title>
<style>
body{{font-family:system-ui,-apple-system,sans-serif;background:#f7f7f8;color:#1f2937;margin:0;display:flex;justify-content:center;padding:64px 16px}}
main{{background:#fff;border:1px solid #e5e7eb;border-radius:8px;padding:24px;max-width:560px;width:100%}}
h1{{font-size:18px;margin:0 0 12px}}p{{font-size:14px;line-height:1.5;margin:8px 0}}
pre{{font-size:12px;background:#f3f4f6;border-radius:6px;padding:8px;overflow:auto;max-height:240px}}
.actions{{display:flex;gap:8px;margin-top:16px}}
a.button{{font-size:14px;padding:6px 14px;border-radius:6px;text-decoration:none;border:1px solid #d1d5db;color:#1f2937}}
a.run{{background:#3b82f6;border-color:#3b82f6;color:#fff}}
</style></head>
<body><main>
<h1>Run from link</h1>
<p>This link runs {what} as you.</p>
{args}
<div class="actions"><a class="button run" href="{href}">Run</a><a class="button" href="/">Cancel</a></div>
</main></body></html>"#,
        what = escape_html(&describe_run(path)),
        href = escape_html(uri),
    );
    let mut response = (StatusCode::FORBIDDEN, body).into_response();
    let headers = response.headers_mut();
    for (name, value) in [
        (header::CONTENT_TYPE, "text/html; charset=utf-8"),
        (
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'",
        ),
        (header::X_FRAME_OPTIONS, "DENY"),
        (header::CACHE_CONTROL, "no-store"),
        (header::REFERRER_POLICY, "no-referrer"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    response
}
