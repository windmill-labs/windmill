/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

use axum::body::Body;
use axum::response::Response;
use http::{HeaderMap, StatusCode};
use windmill_common::apps::anonymous_app_domain;
pub use windmill_common::apps::PUBLIC_APP_DOMAIN;
use windmill_common::error::{Error, Result};

use crate::apps::EmbedTokenResponse;

lazy_static::lazy_static! {
    /// Off the public app domain, an anonymous app's page points to it when the app's id is at
    /// most this, and is not found otherwise. Unset, every one points there, so that links shared
    /// before anonymous apps moved keep working until a cutover is set. An id rather than a date:
    /// ids grow with creation and outlive version retention, which prunes the versions a date
    /// would read.
    static ref PUBLIC_APP_MOVED_MAX_APP_ID: Option<i64> =
        std::env::var("PUBLIC_APP_MOVED_MAX_APP_ID").ok().and_then(|v| {
            let parsed = v.trim().parse().ok();
            if parsed.is_none() {
                tracing::error!("PUBLIC_APP_MOVED_MAX_APP_ID={v} is not an app id, ignored");
            }
            parsed
        });
}

tokio::task_local! {
    static ON_PUBLIC_APP_DOMAIN: bool;
}

/// The hostname a header names, without its port; the first one of a list.
/// Hostnames are case-insensitive and may end in a dot, so `WMILL.app.` must still count as the
/// domain: a variant read as another host would skip the whitelist.
fn header_hostname<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let value = headers.get(name)?.to_str().ok()?.split(',').next()?.trim();
    value
        .split(':')
        .next()
        .map(|h| h.strip_suffix('.').unwrap_or(h))
}

/// `X-Forwarded-Host` counts only in debug builds, for the dev server's proxy, which rewrites
/// `Host`. Page scripts can set it, and a CDN forwards it, so in production it would let a
/// request on another host pass for the public app domain.
fn is_public_app_host(headers: &HeaderMap, domain: &str) -> bool {
    let domain = domain.strip_suffix('.').unwrap_or(domain);
    let is_domain =
        |name| header_hostname(headers, name).is_some_and(|h| h.eq_ignore_ascii_case(domain));
    is_domain("host") || (cfg!(debug_assertions) && is_domain("x-forwarded-host"))
}

/// Restricts the public app domain to whitelisted routes, and records whether a request came in
/// on it, for the `apps_u` routes that keep anonymous apps off every other host on the cloud.
pub async fn public_app_domain_filter(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let Some(public_domain) = PUBLIC_APP_DOMAIN.as_deref() else {
        return next.run(req).await;
    };
    let on_public_domain = is_public_app_host(req.headers(), public_domain);
    if on_public_domain {
        let path = req.uri().path();
        if has_dot_segment_or_backslash(path)
            || !is_public_route_allowed(path, anonymous_app_domain().is_none())
        {
            tracing::warn!(
                "Rejected request to {} on public app domain {}",
                path,
                public_domain
            );
            return Response::builder()
                .status(StatusCode::FORBIDDEN)
                .body(Body::from(
                    "Access forbidden: route not allowed on public app domain",
                ))
                .unwrap();
        }
    }
    ON_PUBLIC_APP_DOMAIN
        .scope(on_public_domain, next.run(req))
        .await
}

/// Refuses an anonymous app's content to a request that did not come in on the public app
/// domain, on the cloud. Fails closed: a request that skipped the filter counts as off it.
pub fn refuse_anonymous_app_off_public_domain(anonymous: bool) -> Result<()> {
    if anonymous && anonymous_apps_confined_away() {
        return Err(Error::NotFound("App not found".to_string()));
    }
    Ok(())
}

/// Whether this request is one anonymous apps are kept from: on the cloud, off the public app
/// domain.
pub fn anonymous_apps_confined_away() -> bool {
    anonymous_app_domain().is_some() && !on_public_app_domain()
}

/// Whether this request came in on the public app domain.
pub fn on_public_app_domain() -> bool {
    ON_PUBLIC_APP_DOMAIN.try_with(|v| *v).unwrap_or(false)
}

/// What an anonymous app's embedder gets off the public app domain, on the cloud: where the app
/// moved, for an app at most `PUBLIC_APP_MOVED_MAX_APP_ID`, and not found past it, so that an
/// app created after the cutover is never reached through a main-host URL.
pub fn anonymous_app_moved(anonymous: bool, app_id: i64) -> Result<Option<EmbedTokenResponse>> {
    if !(anonymous && anonymous_apps_confined_away()) {
        return Ok(None);
    }
    if !PUBLIC_APP_MOVED_MAX_APP_ID.is_none_or(|max| app_id <= max) {
        return Err(Error::NotFound("App not found".to_string()));
    }
    Ok(Some(EmbedTokenResponse {
        moved_to: anonymous_app_domain().map(str::to_string),
        ..Default::default()
    }))
}

/// The frontend's own files (`/_app/...`, `static/`), which the app pages load and which the
/// backend serves where no CDN does. Never author content: apps reach their content through
/// `/api`. Only files that exist: any other path gets the SPA shell, whose client-side routing
/// would put the product's pages on the domain.
fn is_frontend_asset(path: &str) -> bool {
    looks_like_frontend_file(path) && crate::static_assets::is_embedded_file(path)
}

fn looks_like_frontend_file(path: &str) -> bool {
    !path.starts_with("/api/")
        && path
            .rsplit('/')
            .next()
            .and_then(|name| name.rsplit_once('.'))
            .is_some_and(|(stem, ext)| !stem.is_empty() && !ext.eq_ignore_ascii_case("html"))
}

/// The whitelist matches the raw path and its `*` tails accept anything (`/public/../openapi.html`
/// matches `/public/*`), so it must not rest on every downstream lookup leaving `.`/`..` unresolved:
/// rust-embed's disk mode resolves them, and reads `\` as `/`. Refused percent-encoded too.
fn has_dot_segment_or_backslash(path: &str) -> bool {
    let decoded = urlencoding::decode_binary(path.as_bytes());
    let decoded = String::from_utf8_lossy(&decoded);
    decoded.contains('\\') || decoded.split('/').any(|s| s == "." || s == "..")
}

/// Sign-in and OAuth routes, and routes that answer only a signed-in caller, refused on the public
/// app domain on the cloud: only anonymous apps are served there, so a session there has no use,
/// and its cookie would sit on the origin of author-written content. A self-hosted public domain
/// may serve login-required apps.
const SESSION_ROUTES: &[&str] = &[
    "/api/auth/login",
    "/api/oauth/login/*",
    "/api/oauth/connect/*",
    "/oauth/callback/*",
    "/api/mcp/oauth/callback",
    "/user/login_callback/*",
    "/api/oauth/list_connects",
    "/api/oauth/list_logins",
    "/api/oauth/get_connect/*",
    "/api/w/*/resources/list",
    "/api/w/*/resources/exists/*",
    "/api/w/*/resources/type/get/*",
    "/api/w/*/resources/type/listnames",
    "/api/w/*/folders/listnames",
    "/api/workspaces/users",
];

/// HTTP routes, served on the public app domain on the cloud only. Which of them answer there is
/// decided per route (`triggers::http::handler::check_route_host`).
const HTTP_ROUTES: &str = "/api/r/*";

fn is_public_route_allowed(path: &str, self_hosted: bool) -> bool {
    let extra = if self_hosted {
        SESSION_ROUTES.iter().any(|p| matches_pattern(path, p))
    } else {
        matches_pattern(path, HTTP_ROUTES)
    };
    extra || is_public_route_whitelisted(path)
}

fn is_public_route_whitelisted(path: &str) -> bool {
    if is_frontend_asset(path) {
        return true;
    }
    // Whitelisted route patterns for public app domain
    let whitelist = [
        // Public app routes
        "/api/ee_license",
        "/api/w/*/users/whoami",
        "/api/w/*/apps_u/*",
        "/api/w/*/jobs_u/getupdate_sse/*",
        // What an app reads of the jobs it started: raw apps wait on results by polling, and
        // low-code apps fall back to polling where SSE does not get through.
        "/api/w/*/jobs_u/getupdate/*",
        "/api/w/*/jobs_u/get/*",
        "/api/w/*/jobs_u/completed/get_result_maybe/*",
        "/api/w/*/jobs_u/get_completed_logs_tail/*",
        "/api/w/*/jobs_u/queue/cancel/*",
        "/api/users/whoami",
        "/api/apps_u/*",
        "/public/*",
        "/a/*",
    ];

    for pattern in &whitelist {
        if matches_pattern(path, pattern) {
            return true;
        }
    }

    false
}

/// A `*` segment matches exactly one path segment, except as the pattern's last segment,
/// where it matches the rest of the path: many routes end in a path argument of their own,
/// which must not be read as the tail of an allowed route.
fn matches_pattern(path: &str, pattern: &str) -> bool {
    let mut path_segs = path.split('/');
    let mut pattern_segs = pattern.split('/').peekable();
    while let Some(p) = pattern_segs.next() {
        let Some(s) = path_segs.next() else {
            return false;
        };
        if p == "*" {
            if pattern_segs.peek().is_none() {
                return true;
            }
            if s.is_empty() {
                return false;
            }
        } else if p != s {
            return false;
        }
    }
    path_segs.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_matches_pattern_exact() {
        assert!(matches_pattern("/api/version", "/api/version"));
        assert!(!matches_pattern("/api/versions", "/api/version"));
    }

    #[test]
    fn test_matches_pattern_wildcard_middle() {
        assert!(matches_pattern(
            "/api/w/my-workspace/apps_u/my-app",
            "/api/w/*/apps_u/*"
        ));
        assert!(matches_pattern(
            "/api/w/workspace123/jobs_u/job456",
            "/api/w/*/jobs_u/*"
        ));
        assert!(!matches_pattern(
            "/api/w/workspace/apps/my-app",
            "/api/w/*/apps_u/*"
        ));
    }

    #[test]
    fn test_matches_pattern_wildcard_end() {
        assert!(matches_pattern("/api/r/some/path", "/api/r/*"));
        assert!(matches_pattern("/api/auth/login", "/api/auth/*"));
        assert!(matches_pattern("/public/asset.css", "/public/*"));
        assert!(!matches_pattern("/api/admin/users", "/api/r/*"));
    }

    #[test]
    fn test_is_public_route_whitelisted() {
        // Whitelisted routes based on current whitelist
        assert!(is_public_route_whitelisted("/api/ee_license"));
        assert!(is_public_route_whitelisted(
            "/api/w/my-workspace/users/whoami"
        ));
        assert!(is_public_route_whitelisted(
            "/api/w/my-workspace/apps_u/my-app"
        ));
        assert!(looks_like_frontend_file("/Inter-Variable-Italic.woff2"));
        // The frontend the app pages run, served by the backend where no CDN sits in front.
        assert!(looks_like_frontend_file(
            "/_app/immutable/entry/start.Ab1.js"
        ));
        assert!(looks_like_frontend_file("/logo.svg"));
        assert!(!looks_like_frontend_file("/openapi.html"));
        assert!(!looks_like_frontend_file("/openapi.HTML"));
        // A path that names no file gets the SPA shell, and with it the product's pages.
        assert!(!is_public_route_whitelisted("/apps/get/u/foo/bar.x"));
        assert!(!is_public_route_whitelisted(
            "/api/w/ws/variables/get/u/a.b"
        ));
        assert!(!is_public_route_whitelisted("/user/workspaces"));
        // A raw app's `backend.*` call never resolves without its result polling.
        assert!(is_public_route_whitelisted(
            "/api/w/ws/jobs_u/completed/get_result_maybe/0192"
        ));
        assert!(!is_public_route_whitelisted(
            "/api/w/ws/jobs_u/get_logs/0192"
        ));

        // Non-whitelisted routes
        assert!(!is_public_route_whitelisted("/api/version"));
        assert!(!is_public_route_whitelisted("/api/uptodate"));
        assert!(!is_public_route_whitelisted("/api/w/workspace/scripts"));
        assert!(!is_public_route_whitelisted("/api/w/workspace/flows"));
        assert!(!is_public_route_whitelisted(
            "/api/w/workspace/apps/private"
        ));
        assert!(!is_public_route_whitelisted("/api/admin/settings"));
        assert!(!is_public_route_whitelisted("/api/users"));
    }

    #[test]
    fn test_matches_pattern_complex_multiple_wildcards() {
        // Test pattern with two wildcards like "/api/w/*/foo/*"
        assert!(matches_pattern(
            "/api/w/workspace1/s3_proxy/file.txt",
            "/api/w/*/s3_proxy/*"
        ));
        assert!(matches_pattern(
            "/api/w/my-workspace/s3_proxy/path/to/file.jpg",
            "/api/w/*/s3_proxy/*"
        ));
        assert!(matches_pattern(
            "/api/w/test/apps_u/myapp",
            "/api/w/*/apps_u/*"
        ));

        // Should not match if middle part is different
        assert!(!matches_pattern(
            "/api/w/workspace1/other/file.txt",
            "/api/w/*/s3_proxy/*"
        ));
        assert!(!matches_pattern(
            "/api/w/workspace/apps/myapp",
            "/api/w/*/apps_u/*"
        ));

        // Edge cases
        assert!(matches_pattern(
            "/api/w/ws/s3_proxy/a",
            "/api/w/*/s3_proxy/*"
        ));

        // Path must have content after the last wildcard segment
        assert!(matches_pattern(
            "/api/w/ws/s3_proxy/",
            "/api/w/*/s3_proxy/*"
        ));
    }

    #[test]
    fn test_inner_wildcard_matches_one_segment() {
        assert!(!is_public_route_whitelisted(
            "/api/w/ws/variables/get/f/users/whoami"
        ));
        assert!(!is_public_route_whitelisted(
            "/api/w/ws/scripts/get/p/f/apps_u/x"
        ));
        assert!(!is_public_route_whitelisted("/api/w//users/whoami"));
        assert!(!is_public_route_whitelisted("/api/w/ws/users/whoami/x"));
    }

    #[test]
    fn test_is_public_app_host() {
        let headers = |pairs: &[(&'static str, &str)]| {
            let mut h = HeaderMap::new();
            for (k, v) in pairs {
                h.insert(*k, v.parse().unwrap());
            }
            h
        };
        let domain = "apps.example.net";
        assert!(is_public_app_host(
            &headers(&[("host", "apps.example.net:443")]),
            domain
        ));
        // Honoured for the dev server's proxy only: production trusts `Host` alone.
        assert_eq!(
            is_public_app_host(
                &headers(&[
                    ("host", "backend:8000"),
                    ("x-forwarded-host", "apps.example.net, proxy.internal")
                ]),
                domain
            ),
            cfg!(debug_assertions)
        );
        assert!(!is_public_app_host(
            &headers(&[("host", "app.example.com")]),
            domain
        ));
        assert!(is_public_app_host(
            &headers(&[("host", "Apps.Example.NET.:443")]),
            domain
        ));
        assert!(!is_public_app_host(
            &headers(&[("host", "apps.example.net.evil.com")]),
            domain
        ));
        assert!(!is_public_app_host(&headers(&[]), domain));
        assert!(is_public_app_host(
            &headers(&[("host", "apps.example.net")]),
            "Apps.Example.net."
        ));
    }

    #[test]
    fn test_has_dot_segment_or_backslash() {
        for p in [
            "/public/../openapi.html",
            "/a/./x",
            "/a/x/..",
            "/public/%2e%2e/openapi.html",
            "/public/%2E./openapi.html",
            "/public/..%2fopenapi.html",
            "/public/%2e",
            "/public/..\\openapi.html",
            "/public/x%5copenapi.html",
            "/public/x%5Copenapi.html",
        ] {
            assert!(has_dot_segment_or_backslash(p), "{p}");
        }
        for p in [
            "/a/my-app",
            "/public/ws/abc123",
            "/a/my/custom/path",
            "/_app/immutable/entry/start.Ab1.js",
            "/api/w/ws/apps_u/public_app/u%2Fadmin%2Fmy.app",
            "/api/w/ws/apps_u/execute_component/f%2Ffolder%2Fapp...x",
            "/.well-known/x",
        ] {
            assert!(!has_dot_segment_or_backslash(p), "{p}");
        }
    }

    #[test]
    fn test_session_routes_only_where_sign_in_is_allowed() {
        for p in [
            "/api/auth/login",
            "/api/oauth/login/google",
            "/api/oauth/connect/github",
            "/oauth/callback/github",
            "/api/mcp/oauth/callback",
            "/user/login_callback/google",
            "/api/oauth/list_logins",
            "/api/oauth/list_connects",
            "/api/oauth/get_connect/github",
            "/api/w/ws/resources/list",
            "/api/w/ws/resources/exists/u/admin/db",
            "/api/w/ws/resources/type/get/c/my_type",
            "/api/w/ws/resources/type/listnames",
            "/api/w/ws/folders/listnames",
            "/api/workspaces/users",
        ] {
            assert!(is_public_route_allowed(p, true), "{p}");
            assert!(!is_public_route_allowed(p, false), "{p}");
        }
        assert!(is_public_route_allowed(
            "/api/w/ws/apps_u/public_app/abc",
            false
        ));
    }
}
