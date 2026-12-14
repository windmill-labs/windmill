/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

use axum::extract::{FromRequestParts, OriginalUri, Request};
use axum::http::{header, request::Parts, HeaderMap, HeaderValue, Method, StatusCode};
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
/// description or an html result included, so only a `fetch` (Fetch Metadata destination
/// `empty`, mode `cors` or `same-origin`, from this origin or a trusted one) shows the
/// application chose to run. Its body must be JSON, the only type the application sends: a
/// form can send `text/plain`, url-encoded and multipart bodies without any script.
///
/// What is refused instead:
/// - a GET loaded as a page (a link followed, a URL typed) gets a page naming the run, whose
///   button runs it with `fetch`;
/// - a POST loaded as a page (a form submitted) gets a page saying it was not run;
/// - anything else (an image, a frame, a `no-cors` request) gets a JSON refusal.
///
/// A bearer header is the caller's own credential and is never judged. A `token` query
/// parameter is too: on a refused request it authenticates instead of the cookie. A request
/// without Fetch Metadata (plain http, older browsers, non-browser clients) is judged only on
/// where it comes from (`request_site::foreign_request`) and on its body type.
pub async fn run_request_guard(req: Request, next: Next) -> Response {
    let uri = req
        .extensions()
        .get::<OriginalUri>()
        .map_or_else(|| req.uri().clone(), |o| o.0.clone());
    if matches!(*req.method(), Method::HEAD | Method::OPTIONS)
        || !request_site::is_job_start_path(uri.path())
    {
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
    let path_and_query = uri
        .path_and_query()
        .map_or_else(|| uri.path().to_owned(), |pq| pq.as_str().to_owned());
    refusal.respond(req.method(), req.headers(), &path_and_query)
}

trait Respond {
    fn respond(&self, method: &Method, headers: &HeaderMap, path_and_query: &str) -> Response;
}

impl Respond for JobCookieRefusal {
    fn respond(&self, method: &Method, headers: &HeaderMap, path_and_query: &str) -> Response {
        let is = |name: &str, value: &str| {
            headers
                .get(name)
                .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(value.as_bytes()))
        };
        if is("sec-fetch-dest", "document") && is("sec-fetch-mode", "navigate") {
            tracing::info!(page = ?page_of(headers), "a run opened as a page on the session cookie");
            return if *method == Method::GET {
                confirm_run_page(path_and_query)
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

/// Sends the run when the button is pressed, from this page, which is served at the run's own
/// URL: so the request is the page's own `fetch`, which the guard accepts. Nothing on the page
/// or in its URL presses the button.
const RUN_SCRIPT: &str = r#"
const run = document.getElementById('run');
const out = document.getElementById('out');
const status = document.getElementById('status');
const result = document.getElementById('result');
const open = document.getElementById('open');
run.addEventListener('click', async (event) => {
  if (!event.isTrusted) return;
  run.disabled = true;
  run.textContent = 'Running…';
  out.hidden = false;
  status.textContent = 'Running…';
  try {
    const response = await fetch(location.href, { credentials: 'same-origin' });
    const type = response.headers.get('content-type') || '';
    status.textContent = response.ok ? 'Done.' : 'The run answered with status ' + response.status + '.';
    if (/^(text\/(?!html)|application\/(json|x-ndjson)|application\/[^;]*\+json)/i.test(type) || !type) {
      const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
      for (;;) {
        const { value, done } = await reader.read();
        if (done) break;
        result.textContent += value;
      }
      result.hidden = false;
    } else {
      const blob = await response.blob();
      open.href = URL.createObjectURL(blob);
      open.textContent = 'Open the result (' + type.split(';')[0] + ')';
      open.hidden = false;
    }
  } catch (error) {
    status.textContent = 'The answer could not be read here (' + error + '). The run may still have started: check the runs page.';
  }
  run.textContent = 'Run';
});
"#;

fn html_response(body: String, script_nonce: Option<&str>) -> Response {
    let mut response = (StatusCode::FORBIDDEN, body).into_response();
    let csp = match script_nonce {
        Some(nonce) => format!(
            "default-src 'none'; style-src 'unsafe-inline'; script-src 'nonce-{nonce}'; \
             connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
        ),
        None => "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; \
                 form-action 'none'; frame-ancestors 'none'"
            .to_string(),
    };
    let headers = response.headers_mut();
    for (name, value) in [
        (header::CONTENT_TYPE, "text/html; charset=utf-8"),
        (header::X_FRAME_OPTIONS, "DENY"),
        (header::CACHE_CONTROL, "no-store"),
        (header::REFERRER_POLICY, "no-referrer"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    if let Ok(csp) = HeaderValue::from_str(&csp) {
        headers.insert(header::CONTENT_SECURITY_POLICY, csp);
    }
    response
}

/// The page a run URL opened as a page gets instead of running: what it runs, with which
/// arguments, and a button that runs it. It may not be framed, so another page cannot overlay
/// the button.
fn confirm_run_page(uri: &str) -> Response {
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
<div class="actions"><button id="run" class="button run" type="button">Run</button><a class="button" href="/">Cancel</a></div>
<div id="out" hidden><p id="status"></p><pre id="result" hidden></pre><p><a id="open" class="button" hidden></a></p></div>
</main>
<script nonce="{nonce}">{RUN_SCRIPT}</script>
</body></html>"#,
        what = escape_html(&what),
        workspace = escape_html(&workspace),
    );
    html_response(body, Some(&nonce))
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
    html_response(body, None)
}

#[cfg(test)]
mod tests {
    use super::*;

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
