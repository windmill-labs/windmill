//! Regression test for cross-site GET CSRF on the job-run endpoints.
//!
//! `run_wait_result/{p,f,fv}` and `run_and_stream/{p,f,fv,h}` answer GET and start a run. The
//! session cookie is `SameSite=Lax`, so a browser attaches it to a cross-site top-level GET
//! navigation and to every request from a sibling subdomain, and an argument written
//! `$var:<path>` or `$res:<path>` is resolved as the caller: another page could make a
//! logged-in browser run a deployed script or flow, or a generic Hub script, and hand it the
//! user's secrets. CORS hides the response but not the side effect.
//!
//! `CrossSiteGetGuard` refuses such a request. A request carrying its own credential is
//! allowed; the one case that regresses is a signed-in user clicking a `?token=` link from
//! another site, because `extract_token` gives the cookie precedence and exempting the
//! parameter would let `?token=junk` reinstate the vector.
//!
//! This test pins down:
//!   - every GET run endpoint, Hub and workspace paths alike, refuses a cookie GET from
//!     another site, same-site included, whether `Sec-Fetch-Site` says so or, with no such
//!     header (plain http), a cross-host `Referer`,
//!   - a junk `token` query parameter does not buy a pass,
//!   - a cookie GET from the instance's own pages, a typed URL or a non-browser client, and one
//!     from a site listed in `SESSION_COOKIE_TRUSTED_ORIGINS`, reaches the handler,
//!   - a POST from another site does not authenticate on the cookie, but does on its own
//!     `?token=`,
//!   - a Hub-script request with its own credential (bearer, or `?token=` and no cookie), or
//!     sent as a same-origin POST, gets through.
//!
//! No runnable exists and no Hub is contacted. A request that gets past the guard fails as
//! not-found on a workspace path, and for a Hub path on fetching it from a Hub pointed at a
//! closed port. Its id is above `PRIVATE_HUB_MIN_VERSION`, so the fetch does not fall back to
//! the public Hub.

use reqwest::StatusCode;
use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

const HUB_GETS: [&str; 2] = [
    "run_wait_result/p/hub/10000001/absent",
    "run_and_stream/p/hub/10000001/absent",
];
const WORKSPACE_GETS: [&str; 7] = [
    "run_wait_result/p/u/test-user/absent",
    "run_wait_result/f/u/test-user/absent",
    "run_wait_result/fv/999999",
    "run_and_stream/p/u/test-user/absent",
    "run_and_stream/f/u/test-user/absent",
    "run_and_stream/fv/999999",
    "run_and_stream/h/1a2b3c4d5e6f7a8b",
];
const TRUSTED_SITE: &str = "dash.example";

async fn send(req: reqwest::RequestBuilder) -> anyhow::Result<(StatusCode, String)> {
    let resp = req.send().await?;
    let status = resp.status();
    Ok((status, resp.text().await?))
}

#[sqlx::test(fixtures("base"))]
async fn test_cross_site_get_cannot_start_runs(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    // Read once, on the first request: set before the server handles any.
    std::env::set_var("SESSION_COOKIE_TRUSTED_ORIGINS", TRUSTED_SITE);

    let server = ApiServer::start(db.clone()).await?;
    windmill_common::HUB_BASE_URL.store(std::sync::Arc::new("http://127.0.0.1:1".to_string()));
    let base = format!(
        "http://localhost:{}/api/w/test-workspace/jobs",
        server.addr.port()
    );
    let client = reqwest::Client::new();
    let cookie_get = |path: &str| {
        client
            .get(format!("{base}/{path}"))
            .header("Cookie", "token=SECRET_TOKEN")
    };

    // ---- CORE REGRESSION: a cookie GET from another site cannot start a run.
    for path in HUB_GETS.iter().chain(WORKSPACE_GETS.iter()) {
        let refused = [
            (
                "Sec-Fetch-Site: cross-site",
                cookie_get(path).header("Sec-Fetch-Site", "cross-site"),
            ),
            // A sibling subdomain gets the `SameSite=Lax` cookie on every request.
            (
                "Sec-Fetch-Site: same-site",
                cookie_get(path).header("Sec-Fetch-Site", "same-site"),
            ),
            // Plain http gets no `Sec-Fetch-*` at all, so `Referer` is the only signal left.
            (
                "cross-host Referer with no Sec-Fetch-Site",
                cookie_get(path).header("Referer", "http://other.example/page"),
            ),
            // The cookie outranks a `token` query parameter when authenticating.
            (
                "junk ?token= next to the cookie",
                client
                    .get(format!("{base}/{path}?token=junk"))
                    .header("Cookie", "token=SECRET_TOKEN")
                    .header("Sec-Fetch-Site", "cross-site"),
            ),
        ];
        for (name, req) in refused {
            let (status, body) = send(req).await?;
            assert_eq!(
                status,
                StatusCode::FORBIDDEN,
                "{path} [{name}] must be refused: {body}"
            );
            assert!(
                body.contains("SESSION_COOKIE_TRUSTED_ORIGINS"),
                "{path} [{name}] must name the setting: {body}"
            );
        }
    }

    // ---- The instance's own pages, a typed URL, a non-browser client and a trusted site keep
    // the cookie, and reach the handler, which fails on the absent runnable.
    let trusted_referer = format!("https://{TRUSTED_SITE}/page");
    for path in WORKSPACE_GETS {
        let own = [
            (
                "Sec-Fetch-Site: same-origin",
                cookie_get(path).header("Sec-Fetch-Site", "same-origin"),
            ),
            (
                "Sec-Fetch-Site: none",
                cookie_get(path).header("Sec-Fetch-Site", "none"),
            ),
            ("no browser headers", cookie_get(path)),
            (
                "trusted site",
                cookie_get(path)
                    .header("Sec-Fetch-Site", "same-site")
                    .header("Referer", trusted_referer.as_str()),
            ),
        ];
        for (name, req) in own {
            let (status, body) = send(req).await?;
            assert!(
                status != StatusCode::FORBIDDEN && !body.contains("SESSION_COOKIE_TRUSTED_ORIGINS"),
                "{path} [{name}] must reach the handler (got {status}): {body}"
            );
        }
    }

    // A path with two leading `/` is refused when parsed, so it cannot be read as a workspace
    // path by one step and as `hub/…` by the next.
    let path = "run_and_stream/p///hub/10000001/absent?skip_preprocessor=true";
    let (status, body) = send(cookie_get(path).header("Sec-Fetch-Site", "same-origin")).await?;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "{path} must be refused: {body}"
    );

    // ---- A POST from another site does not authenticate on the cookie.
    let hub = HUB_GETS[1];
    for (name, headers) in [
        ("same-site", &[("Sec-Fetch-Site", "same-site")][..]),
        (
            "Origin on another host",
            &[("Origin", "http://sibling.localhost")][..],
        ),
    ] {
        let mut req = client
            .post(format!("{base}/{hub}"))
            .header("Cookie", "token=SECRET_TOKEN")
            .json(&serde_json::json!({}));
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        let (status, body) = send(req).await?;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "POST [{name}] must not use the cookie: {body}"
        );
    }

    // ---- A Hub-script request that carries its own credential, or is a same-origin POST,
    // gets through.
    let allowed = [
        (
            "cross-origin bearer token",
            client
                .get(format!("{base}/{hub}"))
                .header("Authorization", "Bearer SECRET_TOKEN")
                .header("Sec-Fetch-Site", "cross-site"),
        ),
        (
            "cross-origin ?token= with no cookie",
            client
                .get(format!("{base}/{hub}?token=SECRET_TOKEN"))
                .header("Sec-Fetch-Site", "cross-site"),
        ),
        (
            "same-origin POST with the cookie",
            client
                .post(format!("{base}/{hub}"))
                .header("Cookie", "token=SECRET_TOKEN")
                .header("Sec-Fetch-Site", "same-origin")
                .json(&serde_json::json!({})),
        ),
        (
            "same-site POST with ?token= next to the cookie",
            client
                .post(format!("{base}/{hub}?token=SECRET_TOKEN"))
                .header("Cookie", "token=junk")
                .header("Sec-Fetch-Site", "same-site")
                .json(&serde_json::json!({})),
        ),
    ];
    for (name, req) in allowed {
        let (status, body) = send(req).await?;
        assert!(
            body.contains("127.0.0.1:1"),
            "{name} must get past the guard to the Hub fetch (got {status}): {body}"
        );
    }

    Ok(())
}
