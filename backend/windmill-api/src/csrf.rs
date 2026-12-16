/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

use axum::extract::{FromRequestParts, OriginalUri, Request};
use axum::http::{header, request::Parts, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Extension;
use windmill_api_auth::request_site::{self, intent_refusal, FetchMetadata, JobCookieRefusal};
use windmill_common::error::Error;
use windmill_common::users::COOKIE_NAME;

/// Lets a signed approval link (`jobs_u/resume|cancel`) act on the session cookie only when the
/// user or a script asked for it: the signature authorizes, the cookie only names the approver,
/// so a link followed from another site is accepted, and an image or frame pointing at it is
/// not. HEAD is judged as GET, since axum answers it with the GET handler.
pub struct CrossSiteGetGuard {
    intent: Option<FetchMetadata>,
    /// The page that sent the request, for the log (the request span carries its URI).
    page: Option<String>,
}

impl CrossSiteGetGuard {
    /// For a handler called directly by the server rather than for a browser request.
    pub const SERVER_CALL: Self = CrossSiteGetGuard { intent: None, page: None };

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
        if parts.method != Method::GET && parts.method != Method::HEAD {
            return Ok(pass);
        }
        let Some(intent) = intent_refusal(&parts.headers) else {
            return Ok(pass);
        };
        if request_site::has_query_token(&parts.uri) || has_bearer(&parts.headers) {
            return Ok(pass);
        }
        let has_session_cookie =
            Extension::<tower_cookies::Cookies>::from_request_parts(parts, state)
                .await
                .is_ok_and(|Extension(cookies)| cookies.get(COOKIE_NAME).is_some());
        if !has_session_cookie {
            return Ok(pass);
        }
        Ok(CrossSiteGetGuard { intent: Some(intent), page: page_of(&parts.headers) })
    }
}

/// Layered on the jobs router: a request that would start a job and authenticates on the session
/// cookie alone must be sent by a script of one of the instance's own pages. A browser attaches
/// the cookie to whatever a page of the instance makes it load, a link a member wrote in a
/// description or an html result included, so only a `fetch` (Fetch Metadata mode `cors` or
/// `same-origin`, destination `empty` or none, from this origin or a trusted one) shows the
/// application chose to run. Without Fetch Metadata its body must be JSON: a form can send
/// `text/plain`, url-encoded and multipart bodies without any script.
///
/// What is refused instead:
/// - a GET loaded as a page (a link followed, a URL typed) gets a page naming the run, whose
///   button opens the URL again with a confirmation ([`CONFIRMATION_PARAM`]) that lets it
///   through, so the run answers that page load as it always has;
/// - a POST loaded as a page (a form submitted) gets a page saying it was not run;
/// - a frame gets a page saying it was not run and how to embed one;
/// - anything else (an image, a `no-cors` request) gets a JSON refusal.
///
/// A bearer header is the caller's own credential and is never judged. A `token` query
/// parameter is too: on a refused request it authenticates instead of the cookie. A request
/// without Fetch Metadata (plain http, older browsers, most non-browser clients) is judged only
/// on where it comes from (`request_site::foreign_request`) and on its body type; one with a
/// `cors` or `same-origin` mode and no destination (Node's `fetch`) only on where it comes from.
pub async fn run_request_guard(req: Request, next: Next) -> Response {
    let uri = req
        .extensions()
        .get::<OriginalUri>()
        .map_or_else(|| req.uri().clone(), |o| o.0.clone());
    // HEAD is judged like GET, so no route needs to answer HEAD without starting a run.
    if *req.method() == Method::OPTIONS || !request_site::is_job_start_path(uri.path()) {
        return next.run(req).await;
    }
    let has_session_cookie = req
        .extensions()
        .get::<tower_cookies::Cookies>()
        .is_some_and(|cookies| cookies.get(COOKIE_NAME).is_some());
    // With a `token` parameter, `extract_token` already set the cookie aside wherever it is
    // refused here ([`request_site::query_token_outranks_cookie`]).
    if !has_session_cookie || has_bearer(req.headers()) || request_site::has_query_token(&uri) {
        return next.run(req).await;
    }
    let Some(refusal) = request_site::job_cookie_refusal(req.method(), req.headers(), &uri) else {
        return next.run(req).await;
    };
    let session = session_cookies(req.headers());
    let (unconfirmed, ticket) = split_confirmation(&uri);
    if let (Some(ticket), JobCookieRefusal::NotScript(_), &Method::GET) =
        (&ticket, &refusal, req.method())
    {
        if is_page_load(req.headers())
            && confirmation_is_valid(&session, &unconfirmed, ticket, now_secs())
        {
            return next.run(without_confirmation(req)).await;
        }
    }
    refusal.respond(req.method(), req.headers(), &unconfirmed, &session)
}

/// The query parameter the confirmation page adds to the run URL when its Run button is
/// pressed. It is valid only for the session that was shown the page, for that exact URL, and
/// for [`CONFIRMATION_TTL_SECS`]: only a page served to the viewer on the instance's own origin
/// can hold one, so no other page can make the viewer's browser carry it.
const CONFIRMATION_PARAM: &str = "wm_confirm";
const CONFIRMATION_TTL_SECS: i64 = 60;

fn now_secs() -> i64 {
    chrono::Utc::now().timestamp()
}

fn is_page_load(headers: &HeaderMap) -> bool {
    let is = |name: &str, value: &str| {
        headers
            .get(name)
            .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(value.as_bytes()))
    };
    is("sec-fetch-dest", "document") && is("sec-fetch-mode", "navigate")
}

/// The run URL's path and query without the confirmation, and the confirmation. The rest of
/// the query keeps its exact encoding, which is what the confirmation signs.
fn split_confirmation(uri: &Uri) -> (String, Option<String>) {
    let Some(query) = uri.query() else {
        return (uri.path().to_owned(), None);
    };
    let prefix = format!("{CONFIRMATION_PARAM}=");
    let mut ticket = None;
    let rest: Vec<&str> = query
        .split('&')
        .filter(|pair| match pair.strip_prefix(&prefix) {
            Some(value) => {
                ticket = Some(value.to_owned());
                false
            }
            None => true,
        })
        .collect();
    let path_and_query = if rest.is_empty() {
        uri.path().to_owned()
    } else {
        format!("{}?{}", uri.path(), rest.join("&"))
    };
    (path_and_query, ticket)
}

/// The request as the handler must see it: the confirmation is the guard's, not an argument.
fn without_confirmation(mut req: Request) -> Request {
    let strip = |uri: &Uri| -> Uri {
        let (path_and_query, _) = split_confirmation(uri);
        let mut parts = uri.clone().into_parts();
        parts.path_and_query = path_and_query.parse().ok();
        Uri::from_parts(parts).unwrap_or_else(|_| uri.clone())
    };
    let stripped = strip(req.uri());
    *req.uri_mut() = stripped;
    if let Some(OriginalUri(original)) = req.extensions().get::<OriginalUri>().cloned() {
        req.extensions_mut().insert(OriginalUri(strip(&original)));
    }
    req
}

/// Every `token` cookie the request carries, sorted. A browser can send two, and authentication
/// keeps whichever is live, so a ticket is bound to all of them rather than to one it may not use.
fn session_cookies(headers: &HeaderMap) -> String {
    let mut values: Vec<String> = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|h| h.to_str().ok())
        .flat_map(|h| h.split(';'))
        .filter_map(|c| tower_cookies::Cookie::parse_encoded(c.trim()).ok())
        .filter(|c| c.name() == COOKIE_NAME && !c.value().trim().is_empty())
        .map(|c| c.value().trim().to_owned())
        .collect();
    values.sort();
    values.join("\n")
}

fn confirmation_key() -> Vec<u8> {
    use sha2::{Digest, Sha256};
    lazy_static::lazy_static! {
        static ref PROCESS_KEY: [u8; 32] = rand::random();
    }
    let secret = windmill_common::jwt::JWT_SECRET.load();
    if secret.is_empty() {
        return PROCESS_KEY.to_vec();
    }
    let mut hasher = Sha256::new();
    hasher.update(b"windmill run confirmation\n");
    hasher.update(secret.as_bytes());
    hasher.finalize().to_vec()
}

fn confirmation_mac(session: &str, path_and_query: &str, expires: i64) -> hmac::Hmac<sha2::Sha256> {
    use hmac::Mac;
    use sha2::{Digest, Sha256};
    let mut mac = <hmac::Hmac<Sha256> as Mac>::new_from_slice(&confirmation_key())
        .expect("hmac takes any key length");
    mac.update(&Sha256::digest(session.as_bytes()));
    mac.update(format!("\n{path_and_query}\n{expires}").as_bytes());
    mac
}

fn confirmation(session: &str, path_and_query: &str, now: i64) -> String {
    use base64::Engine;
    use hmac::Mac;
    let expires = now + CONFIRMATION_TTL_SECS;
    let tag = confirmation_mac(session, path_and_query, expires)
        .finalize()
        .into_bytes();
    format!(
        "{expires}.{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(tag)
    )
}

fn confirmation_is_valid(session: &str, path_and_query: &str, ticket: &str, now: i64) -> bool {
    use base64::Engine;
    use hmac::Mac;
    let Some((expires, tag)) = ticket.split_once('.') else {
        return false;
    };
    let (Ok(expires), Ok(tag)) = (
        expires.parse::<i64>(),
        base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(tag),
    ) else {
        return false;
    };
    !session.is_empty()
        && now <= expires
        && expires <= now + CONFIRMATION_TTL_SECS
        && confirmation_mac(session, path_and_query, expires)
            .verify_slice(&tag)
            .is_ok()
}

trait Respond {
    fn respond(
        &self,
        method: &Method,
        headers: &HeaderMap,
        path_and_query: &str,
        session: &str,
    ) -> Response;
}

impl Respond for JobCookieRefusal {
    fn respond(
        &self,
        method: &Method,
        headers: &HeaderMap,
        path_and_query: &str,
        session: &str,
    ) -> Response {
        if is_page_load(headers) {
            tracing::info!(page = ?page_of(headers), "a run opened as a page on the session cookie");
            return if *method == Method::GET {
                let ticket = confirmation(session, path_and_query, now_secs());
                confirm_run_page(path_and_query, &ticket)
            } else {
                form_refused_page(path_and_query)
            };
        }
        match self {
            JobCookieRefusal::Foreign(signal) => {
                signal.log("refusing a run on the session cookie");
                Error::PermissionDenied(format!(
                    "a request from another site cannot start a run with the session cookie: \
                     authenticate it with a token (a `token` query parameter or the \
                     `Authorization` header), or open the link from the instance itself. {}",
                    request_site::TRUSTED_ORIGINS_HINT
                ))
                .into_response()
            }
            JobCookieRefusal::NotScript(metadata)
                if ["iframe", "frame", "embed", "object"]
                    .contains(&metadata.dest.to_ascii_lowercase().as_str()) =>
            {
                tracing::warn!(
                    page = page_of(headers).as_deref().unwrap_or("unknown"),
                    sec_fetch_dest = %metadata.dest,
                    "refusing a run embedded in a frame on the session cookie"
                );
                embedded_refused_page(path_and_query)
            }
            JobCookieRefusal::NotScript(metadata) => {
                tracing::warn!(
                    page = page_of(headers).as_deref().unwrap_or("unknown"),
                    sec_fetch_dest = %metadata.dest,
                    sec_fetch_mode = %metadata.mode,
                    "refusing a run on the session cookie that a script of the page did not send; \
                     embed it with a `token` query parameter, or send it with `fetch`"
                );
                Error::PermissionDenied(format!(
                    "a run that authenticates with the session cookie must be sent by a script \
                     (`fetch`, `EventSource`), and the browser sent this one with Sec-Fetch-Dest \
                     `{}` and Sec-Fetch-Mode `{}`. Send it with `fetch`, or authenticate it with \
                     a token: a `token` query parameter or the `Authorization` header.",
                    metadata.dest, metadata.mode
                ))
                .into_response()
            }
            JobCookieRefusal::BodyType(content_type) => (
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                format!(
                    "a run that authenticates with the session cookie takes a JSON body, and this \
                     one is `{content_type}`. Send it as `application/json`, or authenticate it \
                     with a token (the `Authorization` header or a `token` query parameter) to \
                     send any other type."
                ),
            )
                .into_response(),
        }
    }
}

fn has_bearer(headers: &HeaderMap) -> bool {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("Bearer "))
}

fn page_of(headers: &HeaderMap) -> Option<String> {
    [header::REFERER, header::ORIGIN]
        .into_iter()
        .find_map(|h| headers.get(h).and_then(|v| v.to_str().ok()))
        .map(str::to_owned)
}

/// The workspace and the runnable a run URL names: (`w`, `the script u/a/b`, a page of the
/// application showing that runnable when there is one).
fn describe_run(path: &str) -> (String, String, Option<String>) {
    let rest = path.split_once("/api/w/").map_or(path, |(_, r)| r);
    let (workspace, rest) = rest.split_once('/').unwrap_or((rest, ""));
    let workspace = urlencoding::decode(workspace)
        .map(|w| w.into_owned())
        .unwrap_or_else(|_| workspace.to_owned());
    let rest = rest.strip_prefix("jobs/").unwrap_or(rest);
    let rest = ["run_wait_result/", "run_and_stream/", "run_inline/", "run/"]
        .iter()
        .find_map(|p| rest.strip_prefix(p))
        .unwrap_or(rest);
    let ws = urlencoding::encode(&workspace).into_owned();
    let (what, page) = match rest.split_once('/') {
        Some(("p", p)) => (
            format!("the script {p}"),
            (!p.starts_with("hub/")).then(|| format!("/scripts/get/{p}?workspace={ws}")),
        ),
        Some(("h", h)) => (format!("the script with hash {h}"), None),
        Some(("f", p)) => (
            format!("the flow {p}"),
            Some(format!("/flows/get/{p}?workspace={ws}")),
        ),
        Some(("fv", v)) => (format!("the flow version {v}"), None),
        _ => (format!("a job ({rest})"), None),
    };
    (workspace, what, page)
}

/// What a GET run URL passes, as the run receives it: its arguments (the base64 JSON `payload`,
/// and the query keys named by `include_query`), then its other parameters (tag, timeout, …).
fn describe_args(query: &str) -> (String, String) {
    let pairs: Vec<(String, String)> = url::form_urlencoded::parse(query.as_bytes())
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    let included: Vec<String> = pairs
        .iter()
        .filter(|(k, _)| k == "include_query")
        .flat_map(|(_, v)| {
            v.split(',')
                .map(|k| k.trim().to_owned())
                .collect::<Vec<_>>()
        })
        .collect();
    let (mut args, mut options) = (vec![], vec![]);
    for (key, value) in &pairs {
        match key.as_str() {
            "token" => {}
            "payload" => args.push(
                windmill_api_jobs::types::decode_payload::<serde_json::Value>(value.clone())
                    .ok()
                    .and_then(|v| serde_json::to_string_pretty(&v).ok())
                    .unwrap_or_else(|| format!("payload = {value}")),
            ),
            k if included.iter().any(|i| i == k) => args.push(format!("{key} = {value}")),
            _ => options.push(format!("{key} = {value}")),
        }
    }
    (truncated(args.join("\n")), truncated(options.join("\n")))
}

fn truncated(mut text: String) -> String {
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

const PAGE_STYLE: &str = "body{font-family:system-ui,-apple-system,sans-serif;background:#f7f7f8;\
color:#1f2937;margin:0;display:flex;justify-content:center;padding:64px 16px}\
main{background:#fff;border:1px solid #e5e7eb;border-radius:8px;padding:24px;max-width:640px;\
width:100%;box-sizing:border-box}h1{font-size:18px;margin:0 0 12px}\
p{font-size:14px;line-height:1.5;margin:8px 0}\
pre{font-size:12px;background:#f3f4f6;border-radius:6px;padding:8px;overflow:auto;\
max-height:360px;white-space:pre-wrap;word-break:break-word}\
.actions{display:flex;gap:8px;margin-top:16px}\
.button{font:inherit;font-size:14px;padding:6px 14px;border-radius:6px;text-decoration:none;\
border:1px solid #d1d5db;color:#1f2937;background:#fff;cursor:pointer}\
.run{background:#3b82f6;border-color:#3b82f6;color:#fff}.run:disabled{opacity:.6;cursor:default}\
@media (prefers-color-scheme:dark){body{background:#111827;color:#e5e7eb}\
main{background:#1f2937;border-color:#374151}pre{background:#111827}\
.button{background:#1f2937;color:#e5e7eb;border-color:#4b5563}\
.run{background:#3b82f6;border-color:#3b82f6;color:#fff}}";

/// Opens the run URL with the confirmation the page was served with when the button is pressed,
/// so the run answers as it would have without the confirmation: an html, pdf or file result,
/// or a redirect. Only a press by the user does: nothing on the page or in its URL presses it.
const RUN_SCRIPT: &str = r#"
const run = document.getElementById('run');
run.addEventListener('click', (event) => {
  if (!event.isTrusted) return;
  run.disabled = true;
  run.textContent = 'Running…';
  location.assign(run.dataset.href);
});
"#;

/// `framed`: whether the page may show inside a frame, for a page with nothing to press.
fn html_response(body: String, script_nonce: Option<&str>, framed: bool) -> Response {
    let mut response = (StatusCode::FORBIDDEN, body).into_response();
    let script = script_nonce
        .map(|nonce| format!(" script-src 'nonce-{nonce}';"))
        .unwrap_or_default();
    let frame_ancestors = if framed {
        ""
    } else {
        " frame-ancestors 'none';"
    };
    let csp = format!(
        "default-src 'none'; style-src 'unsafe-inline';{script} base-uri 'none'; \
         form-action 'none';{frame_ancestors}"
    );
    let headers = response.headers_mut();
    for (name, value) in [
        (header::CONTENT_TYPE, "text/html; charset=utf-8"),
        (header::CACHE_CONTROL, "no-store"),
        (header::REFERRER_POLICY, "no-referrer"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    if !framed {
        headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    }
    if let Ok(csp) = HeaderValue::from_str(&csp) {
        headers.insert(header::CONTENT_SECURITY_POLICY, csp);
    }
    response
}

/// The page a run URL opened as a page gets instead of running: what it runs, with which
/// arguments, and a button that runs it. It may not be framed, so another page cannot overlay
/// the button.
fn confirm_run_page(uri: &str, ticket: &str) -> Response {
    let (path, query) = uri.split_once('?').unwrap_or((uri, ""));
    let (workspace, what, _) = describe_run(path);
    let (args, options) = describe_args(query);
    let mut args = if args.is_empty() {
        "<p>It passes no arguments.</p>".to_string()
    } else {
        format!(
            "<p>With these arguments:</p><pre>{}</pre>",
            escape_html(&args)
        )
    };
    if !options.is_empty() {
        args.push_str(&format!(
            "<p>And these options:</p><pre>{}</pre>",
            escape_html(&options)
        ));
    }
    let separator = if uri.contains('?') { '&' } else { '?' };
    let run_href = format!("{uri}{separator}{CONFIRMATION_PARAM}={ticket}");
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    let body = format!(
        r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Run from link</title>
<style>{PAGE_STYLE}</style></head>
<body><main>
<h1>Run from link</h1>
<p>This link runs {what} in workspace {workspace} as you.</p>
{args}
<div class="actions"><button id="run" class="button run" type="button" data-href="{run_href}">Run</button><a class="button" href="/">Cancel</a></div>
</main>
<script nonce="{nonce}">{RUN_SCRIPT}</script>
</body></html>"#,
        what = escape_html(&what),
        workspace = escape_html(&workspace),
        run_href = escape_html(&run_href),
    );
    html_response(body, Some(&nonce), false)
}

/// The page a form submitted to a run route gets: nothing ran, and where to run it instead.
fn form_refused_page(uri: &str) -> Response {
    let path = uri.split_once('?').map_or(uri, |(p, _)| p);
    let (workspace, what, page) = describe_run(path);
    let open = page
        .map(|href| {
            format!(
                r#"<a class="button run" href="{}">Open it in Windmill</a>"#,
                escape_html(&href)
            )
        })
        .unwrap_or_default();
    let body = format!(
        r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Not run</title>
<style>{PAGE_STYLE}</style></head>
<body><main>
<h1>Not run</h1>
<p>A form asked to run {what} in workspace {workspace} as you. Runs are started from Windmill itself, so nothing ran.</p>
<div class="actions">{open}<a class="button" href="/">Home</a></div>
</main></body></html>"#,
        what = escape_html(&what),
        workspace = escape_html(&workspace),
    );
    html_response(body, None, false)
}

/// The page a run embedded in a frame gets, shown in the frame: nothing ran, and how to embed it.
fn embedded_refused_page(uri: &str) -> Response {
    let path = uri.split_once('?').map_or(uri, |(p, _)| p);
    let (workspace, what, page) = describe_run(path);
    let open = page
        .map(|href| {
            format!(
                r#"<a class="button run" href="{}" target="_blank" rel="noopener">Open it in Windmill</a>"#,
                escape_html(&href)
            )
        })
        .unwrap_or_default();
    let body = format!(
        r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Not run</title>
<style>{PAGE_STYLE}</style></head>
<body><main>
<h1>Not run</h1>
<p>This frame asked to run {what} in workspace {workspace} with your session, so nothing ran. To embed a run, add a <code>token</code> query parameter with a token that may run it.</p>
<div class="actions">{open}</div>
</main></body></html>"#,
        what = escape_html(&what),
        workspace = escape_html(&workspace),
    );
    html_response(body, None, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_confirmation_holds_for_its_session_and_url_only() {
        let url = "/api/w/ws/jobs/run_wait_result/p/u/a/b?payload=e30%3D&x=1";
        let ticket = confirmation("session", url, 1_000);
        assert!(confirmation_is_valid("session", url, &ticket, 1_000));
        assert!(confirmation_is_valid(
            "session",
            url,
            &ticket,
            1_000 + CONFIRMATION_TTL_SECS
        ));
        assert!(!confirmation_is_valid(
            "session",
            url,
            &ticket,
            1_001 + CONFIRMATION_TTL_SECS
        ));
        assert!(!confirmation_is_valid("other", url, &ticket, 1_000));
        let cookies = |values: &[&str]| {
            let mut headers = HeaderMap::new();
            for v in values {
                headers.append(header::COOKIE, HeaderValue::from_str(v).unwrap());
            }
            session_cookies(&headers)
        };
        let both = cookies(&["a=1; token=mine", "token=parent"]);
        assert_eq!(both, cookies(&["token=parent; token=mine"]));
        let ticket_both = confirmation(&both, url, 1_000);
        assert!(confirmation_is_valid(&both, url, &ticket_both, 1_000));
        assert!(!confirmation_is_valid(
            &cookies(&["token=parent"]),
            url,
            &ticket_both,
            1_000
        ));
        assert!(!confirmation_is_valid(
            "",
            url,
            &confirmation("", url, 1_000),
            1_000
        ));
        assert!(!confirmation_is_valid(
            "session",
            &format!("{url}&y=2"),
            &ticket,
            1_000
        ));
        let (expires, tag) = ticket.split_once('.').unwrap();
        let later = format!("{}.{tag}", expires.parse::<i64>().unwrap() + 3_600);
        assert!(!confirmation_is_valid("session", url, &later, 1_000));

        let confirmed: Uri = format!(
            "/api/w/ws/jobs/run_wait_result/p/u/a/b?payload=e30%3D&{CONFIRMATION_PARAM}={ticket}&x=1"
        )
        .parse()
        .unwrap();
        let (unconfirmed, found) = split_confirmation(&confirmed);
        assert_eq!(unconfirmed, url);
        assert_eq!(found.as_deref(), Some(ticket.as_str()));
        let bare: Uri = format!("/api/w/ws/jobs/run/p/u/a/b?{CONFIRMATION_PARAM}=t")
            .parse()
            .unwrap();
        assert_eq!(split_confirmation(&bare).0, "/api/w/ws/jobs/run/p/u/a/b");
    }

    #[test]
    fn lists_only_what_the_run_receives_as_arguments() {
        // {"a":1}
        let (args, options) =
            describe_args("payload=eyJhIjoxfQ%3D%3D&b=2&include_query=b&tag=x&token=t");
        assert_eq!(args, "{\n  \"a\": 1\n}\nb = 2");
        assert_eq!(options, "include_query = b\ntag = x");
        let (args, options) = describe_args("x=1");
        assert_eq!((args.as_str(), options.as_str()), ("", "x = 1"));
    }

    #[test]
    fn describes_what_a_run_url_starts() {
        assert_eq!(
            describe_run("/api/w/ws/jobs/run_wait_result/p/u/a/b"),
            (
                "ws".to_string(),
                "the script u/a/b".to_string(),
                Some("/scripts/get/u/a/b?workspace=ws".to_string())
            )
        );
        assert_eq!(
            describe_run("/api/w/ws/jobs/run/f/f/x/y").1,
            "the flow f/x/y"
        );
        assert_eq!(describe_run("/api/w/ws/jobs/run/p/hub/1/x").2, None);
    }
}
