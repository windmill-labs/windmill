/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::State;
use axum::response::Response;
use chrono::{DateTime, NaiveDate, Utc};
use http::{HeaderMap, StatusCode};
use windmill_common::apps::anonymous_app_domain;
pub use windmill_common::apps::PUBLIC_APP_DOMAIN;
use windmill_common::db::DB;
use windmill_common::error::{Error, Result};

lazy_static::lazy_static! {
    /// Off the public app domain, an anonymous app's page redirects there when the app was created
    /// before this instant, and is a 404 otherwise. Unset, every one redirects, so that links
    /// shared before anonymous apps moved keep working until a cutover is set. An RFC 3339 time or
    /// a `YYYY-MM-DD` date (UTC).
    static ref PUBLIC_APP_REDIRECT_BEFORE: Option<DateTime<Utc>> =
        std::env::var("PUBLIC_APP_REDIRECT_BEFORE").ok().and_then(|v| {
            let parsed = DateTime::parse_from_rfc3339(&v)
                .map(|d| d.with_timezone(&Utc))
                .ok()
                .or_else(|| {
                    NaiveDate::parse_from_str(&v, "%Y-%m-%d")
                        .ok()
                        .map(|d| d.and_hms_opt(0, 0, 0).unwrap().and_utc())
                });
            if parsed.is_none() {
                tracing::error!("PUBLIC_APP_REDIRECT_BEFORE={v} is neither RFC 3339 nor YYYY-MM-DD, ignored");
            }
            parsed
        });

    /// Page path -> id of the anonymous app it shows, `None` for any other page.
    static ref ANONYMOUS_APP_PAGES: quick_cache::sync::Cache<String, (Instant, Option<i64>)> =
        quick_cache::sync::Cache::new(10_000);
}

/// How long a page's app lookup is reused: a change of the app's mode reaches its page this late.
/// The `apps_u` routes check the stored mode on every request.
const ANONYMOUS_APP_PAGE_TTL: Duration = Duration::from_secs(60);

/// Read once the cutover has passed, when no app can be created before it anymore: app ids grow
/// with creation, and retention later prunes old versions, which would make an old app look new.
static LAST_APP_BEFORE_CUTOVER: tokio::sync::OnceCell<i64> = tokio::sync::OnceCell::const_new();

tokio::task_local! {
    static ON_PUBLIC_APP_DOMAIN: bool;
}

/// The hostname a header names, without its port; the first one of a list.
fn header_hostname<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let value = headers.get(name)?.to_str().ok()?.split(',').next()?.trim();
    value.split(':').next()
}

/// `X-Forwarded-Host` counts too, for a proxy that rewrites `Host` (the dev server does). A
/// browser cannot set it, so no page on another host can pass for the public app domain.
fn is_public_app_host(headers: &HeaderMap, domain: &str) -> bool {
    header_hostname(headers, "host") == Some(domain)
        || header_hostname(headers, "x-forwarded-host") == Some(domain)
}

/// Restricts the public app domain to whitelisted routes, and on the cloud keeps anonymous apps
/// off every other host (`refuse_anonymous_app_off_public_domain`, `main_host_app_page`).
pub async fn public_app_domain_filter(
    State(db): State<DB>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let Some(public_domain) = PUBLIC_APP_DOMAIN.as_deref() else {
        return next.run(req).await;
    };
    let on_public_domain = is_public_app_host(req.headers(), public_domain);
    if on_public_domain {
        let path = req.uri().path();
        if !is_public_route_whitelisted(path) {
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
    } else if anonymous_app_domain().is_some() {
        if let Some(resp) = main_host_app_page(&db, req.uri(), req.headers(), public_domain).await {
            return resp;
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
    anonymous_app_domain().is_some() && !ON_PUBLIC_APP_DOMAIN.try_with(|v| *v).unwrap_or(false)
}

/// The answer to a public app page (`/public/...`, `/a/...`) of an anonymous app off the public
/// app domain: a redirect there, or a 404 past `PUBLIC_APP_REDIRECT_BEFORE`.
/// `None` serves the page as usual, also when the lookup fails: the `apps_u` routes behind the
/// page refuse the app anyway.
async fn main_host_app_page(
    db: &DB,
    uri: &http::Uri,
    headers: &HeaderMap,
    public_domain: &str,
) -> Option<Response> {
    let path = uri.path();
    if !(path.starts_with("/public/") || path.starts_with("/a/")) {
        return None;
    }
    let app_id = match ANONYMOUS_APP_PAGES.get(path) {
        Some((at, v)) if at.elapsed() < ANONYMOUS_APP_PAGE_TTL => v,
        _ => match crate::apps::anonymous_app_page_id(db, path).await {
            Ok(v) => {
                ANONYMOUS_APP_PAGES.insert(path.to_string(), (Instant::now(), v));
                v
            }
            Err(e) => {
                tracing::warn!("could not look up the app behind {path}: {e:#}");
                return None;
            }
        },
    }?;
    let redirect = match *PUBLIC_APP_REDIRECT_BEFORE {
        Some(cutover) if Utc::now() >= cutover => {
            match LAST_APP_BEFORE_CUTOVER
                .get_or_try_init(|| crate::apps::last_app_created_before(db, cutover))
                .await
            {
                Ok(last) => app_id <= *last,
                Err(e) => {
                    tracing::warn!("could not look up the apps created before the cutover: {e:#}");
                    return None;
                }
            }
        }
        _ => true,
    };
    if redirect {
        let scheme = if windmill_common::BASE_URL.load().starts_with("http://") {
            "http"
        } else {
            "https"
        };
        // Only a host on a non-default port carries one, and then both names share it.
        let port = headers
            .get(http::header::HOST)
            .and_then(|h| h.to_str().ok()?.rsplit_once(':'))
            .map(|(_, p)| format!(":{p}"))
            .unwrap_or_default();
        let path_and_query = uri.path_and_query().map_or(path, |pq| pq.as_str());
        let location = format!("{scheme}://{public_domain}{port}{path_and_query}");
        return Some(
            Response::builder()
                .status(StatusCode::FOUND)
                .header(http::header::LOCATION, location)
                .header(http::header::CACHE_CONTROL, "no-store")
                .body(Body::empty())
                .unwrap(),
        );
    }
    Some(
        Response::builder()
            .status(StatusCode::NOT_FOUND)
            .header(http::header::CACHE_CONTROL, "no-store")
            .body(Body::from("Not found"))
            .unwrap(),
    )
}

fn is_public_route_whitelisted(path: &str) -> bool {
    // Whitelisted route patterns for public app domain
    let whitelist = [
        // Public app routes
        "/api/ee_license",
        "/api/w/*/users/whoami",
        "/api/w/*/apps_u/*",
        "/api/w/*/resources/list",
        "/api/w/*/jobs_u/getupdate_sse/*",
        "/api/auth/login",
        "/api/w/*/folders/listnames",
        "/api/w/*/resources/exists/*",
        "/api/w/*/resources/type/get/*",
        "/api/w/*/resources/type/listnames",
        "/api/oauth/login/*",
        "/api/oauth/connect/*",
        "/oauth/callback/*",
        "/api/mcp/oauth/callback",
        "/user/login_callback/*",
        "/api/workspaces/users",
        "/api/users/whoami",
        "/api/apps_u/*",
        "/api/oauth/list_connects",
        "/api/oauth/list_logins",
        "/public/*",
        "/a/*",
        "/api/oauth/get_connect/*",
        "/Inter-Variable.woff2",
        "/Inter-Variable-Italic.woff2",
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
        assert!(is_public_route_whitelisted(
            "/api/w/workspace/resources/list"
        ));
        assert!(is_public_route_whitelisted("/Inter-Variable-Italic.woff2"));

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
        assert!(is_public_route_whitelisted(
            "/api/w/ws/resources/type/get/c/my_type"
        ));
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
        assert!(is_public_app_host(
            &headers(&[
                ("host", "backend:8000"),
                ("x-forwarded-host", "apps.example.net, proxy.internal")
            ]),
            domain
        ));
        assert!(!is_public_app_host(
            &headers(&[("host", "app.example.com")]),
            domain
        ));
        assert!(!is_public_app_host(
            &headers(&[("host", "apps.example.net.evil.com")]),
            domain
        ));
        assert!(!is_public_app_host(&headers(&[]), domain));
    }
}
