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
//! allowed, and on such a GET `extract_token` authenticates on a `?token=` parameter rather
//! than the cookie, so a junk one fails instead of acting as the signed-in user.
//!
//! This test pins down:
//!   - every GET run endpoint, Hub and workspace paths alike, refuses a cookie GET from
//!     another site, same-site included, whether `Sec-Fetch-Site` says so or, with no such
//!     header (plain http), a cross-host `Referer`,
//!   - a `token` query parameter outranks the cookie there: a junk one does not authenticate,
//!     a valid one runs as itself,
//!   - a cookie GET from the instance's own pages, a typed URL or a non-browser client, and one
//!     from a site listed in `SESSION_COOKIE_TRUSTED_ORIGINS`, reaches the handler,
//!   - a cookie request starting a run is refused unless its Fetch Metadata shows a script's
//!     request: a run opened as a page gets a page whose button opens it again with a
//!     confirmation that lets it through, a frame and a form submitted to a run route get a
//!     page saying nothing ran, and without Fetch Metadata a cookie POST takes only a JSON body,
//!   - a signed approval link is refused only as a subresource,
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

    // ---- On such a GET a `token` query parameter outranks the cookie: a valid one runs as its
    // own identity, a junk one fails to authenticate rather than falling back to the session.
    for path in WORKSPACE_GETS {
        for (name, site, dest, mode, user) in [
            (
                "cross-site link",
                "cross-site",
                "document",
                "navigate",
                "?1",
            ),
            (
                "click on the instance's page",
                "same-origin",
                "document",
                "navigate",
                "?1",
            ),
            ("typed URL", "none", "document", "navigate", "?1"),
            (
                "image on the instance's page",
                "same-origin",
                "image",
                "no-cors",
                "?0",
            ),
        ] {
            let with_token = |token: &str, cookie: &str| {
                client
                    .get(format!("{base}/{path}?token={token}"))
                    .header("Cookie", format!("token={cookie}"))
                    .header("Sec-Fetch-Site", site)
                    .header("Sec-Fetch-Dest", dest)
                    .header("Sec-Fetch-Mode", mode)
                    .header("Sec-Fetch-User", user)
            };
            let (status, body) = send(with_token("junk", "SECRET_TOKEN")).await?;
            assert_eq!(
                status,
                StatusCode::UNAUTHORIZED,
                "{path} [{name}] with a junk ?token= must not use the cookie: {body}"
            );
            let (status, body) = send(with_token("SECRET_TOKEN", "junk")).await?;
            assert!(
                status != StatusCode::FORBIDDEN && status != StatusCode::UNAUTHORIZED,
                "{path} [{name}] with a valid ?token= must reach the handler (got {status}): {body}"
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

    // ---- A cookie GET from the instance's own page must be one the user or a script made:
    // an image, a frame or a navigation started without the user is refused.
    let fetch_metadata = |path: &str, site: &str, dest: &str, mode: &str, user: Option<&str>| {
        let req = cookie_get(path)
            .header("Sec-Fetch-Site", site)
            .header("Sec-Fetch-Dest", dest)
            .header("Sec-Fetch-Mode", mode);
        match user {
            Some(user) => req.header("Sec-Fetch-User", user),
            None => req,
        }
    };
    for path in WORKSPACE_GETS {
        for (site, dest, mode, user) in [
            ("same-origin", "image", "no-cors", None),
            ("same-origin", "empty", "no-cors", None),
            ("same-origin", "style", "no-cors", None),
        ] {
            let (status, body) = send(fetch_metadata(path, site, dest, mode, user)).await?;
            assert_eq!(
                status,
                StatusCode::FORBIDDEN,
                "{path} [{dest}/{mode}] must be refused: {body}"
            );
            assert!(
                body.contains(&format!("Sec-Fetch-Dest `{dest}`")),
                "{path} [{dest}/{mode}] must name what the browser sent: {body}"
            );
        }
        let resp = fetch_metadata(path, "same-origin", "iframe", "navigate", None)
            .send()
            .await?;
        let frame = resp.headers().get("x-frame-options").cloned();
        let (status, body) = (resp.status(), resp.text().await?);
        assert!(
            status == StatusCode::FORBIDDEN && body.contains("This frame asked") && frame.is_none(),
            "{path} in a frame must show in the frame that nothing ran (got {status}): {body}"
        );
        // A run opened as a page, a link clicked or a URL typed included, gets a page naming
        // the run whose button opens it with a confirmation; the page may not be framed.
        for (site, user) in [
            ("same-origin", Some("?1")),
            ("same-origin", None),
            ("none", None),
            ("cross-site", Some("?1")),
        ] {
            let resp = fetch_metadata(path, site, "document", "navigate", user)
                .send()
                .await?;
            let frame = resp.headers().get("x-frame-options").cloned();
            let status = resp.status();
            let body = resp.text().await?;
            assert_eq!(
                status,
                StatusCode::FORBIDDEN,
                "{path} [{site} {user:?}]: {body}"
            );
            assert!(
                body.contains("Run from link") && body.contains(r#"<button id="run""#),
                "{path} [{site} {user:?}] must offer to run it: {body}"
            );
            assert_eq!(frame.as_ref().map(|v| v.as_bytes()), Some(&b"DENY"[..]));
            if user.is_none() {
                continue;
            }
            let confirmed = body
                .split(r#"data-href=""#)
                .nth(1)
                .and_then(|rest| rest.split('"').next())
                .expect("the Run button names its URL")
                .replace("&amp;", "&");
            let (status, body) = send(
                client
                    .get(format!(
                        "http://localhost:{}{confirmed}",
                        server.addr.port()
                    ))
                    .header("Cookie", "token=SECRET_TOKEN")
                    .header("Sec-Fetch-Site", "same-origin")
                    .header("Sec-Fetch-Dest", "document")
                    .header("Sec-Fetch-Mode", "navigate")
                    .header("Sec-Fetch-User", "?1"),
            )
            .await?;
            assert!(
                status != StatusCode::FORBIDDEN,
                "{path} [{site}] opened with its confirmation must reach the handler (got {status}): {body}"
            );
        }
        for (site, dest, mode, user) in [
            ("same-origin", "empty", "cors", None),
            ("same-origin", "empty", "same-origin", None),
        ] {
            let (status, body) = send(fetch_metadata(path, site, dest, mode, user)).await?;
            assert!(
                status != StatusCode::FORBIDDEN,
                "{path} [{site} {dest}/{mode} {user:?}] must reach the handler (got {status}): {body}"
            );
        }
        // A bearer header is the caller's own choice, whatever the browser says.
        let (status, body) = send(
            fetch_metadata(path, "same-origin", "image", "no-cors", None)
                .header("Authorization", "Bearer SECRET_TOKEN"),
        )
        .await?;
        assert!(
            status != StatusCode::FORBIDDEN,
            "{path} with a bearer header must reach the handler (got {status}): {body}"
        );
    }

    // ---- A signed approval link opened from another site keeps working; loaded as an image it
    // does not act with the viewer's session.
    let resume = format!(
        "http://localhost:{}/api/w/test-workspace/jobs_u/resume/{}/0/{}",
        server.addr.port(),
        uuid::Uuid::nil(),
        "0".repeat(64)
    );
    let approval = |dest: &str, mode: &str, user: Option<&str>| {
        let req = client
            .get(&resume)
            .header("Cookie", "token=SECRET_TOKEN")
            .header("Sec-Fetch-Site", "cross-site")
            .header("Sec-Fetch-Dest", dest)
            .header("Sec-Fetch-Mode", mode);
        match user {
            Some(user) => req.header("Sec-Fetch-User", user),
            None => req,
        }
    };
    let (status, body) = send(approval("image", "no-cors", None)).await?;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "approval link as an image: {body}"
    );
    let (status, body) = send(approval("document", "navigate", Some("?1"))).await?;
    assert!(
        !body.contains("Sec-Fetch-Dest"),
        "a clicked approval link must reach the handler (got {status}): {body}"
    );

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

    // ---- A form submitted to a run route runs nothing; a script's cookie run takes any body,
    // and without Fetch Metadata only JSON; a bearer header takes any type.
    let run = format!("{base}/run/p/u/test-user/absent");
    let (status, body) = send(
        client
            .post(&run)
            .header("Cookie", "token=SECRET_TOKEN")
            .header("Sec-Fetch-Site", "same-origin")
            .header("Sec-Fetch-Dest", "document")
            .header("Sec-Fetch-Mode", "navigate")
            .header("Sec-Fetch-User", "?1")
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body("a=1"),
    )
    .await?;
    assert!(
        status == StatusCode::FORBIDDEN && body.contains("Not run"),
        "a submitted form must not run (got {status}): {body}"
    );
    for content_type in ["text/plain", "application/x-www-form-urlencoded"] {
        let (status, body) = send(
            client
                .post(&run)
                .header("Cookie", "token=SECRET_TOKEN")
                .header("Content-Type", content_type)
                .body("a=1"),
        )
        .await?;
        assert_eq!(
            status,
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "{content_type} on the cookie: {body}"
        );
    }
    let (status, body) = send(
        client
            .post(&run)
            .header("Cookie", "token=SECRET_TOKEN")
            .header("Sec-Fetch-Site", "same-origin")
            .header("Sec-Fetch-Dest", "empty")
            .header("Sec-Fetch-Mode", "cors")
            .header("Content-Type", "text/plain")
            .body("a=1"),
    )
    .await?;
    assert!(
        status == StatusCode::NOT_FOUND,
        "a script's cookie run takes any body type (got {status}): {body}"
    );
    let (status, body) = send(
        client
            .post(&run)
            .header("Authorization", "Bearer SECRET_TOKEN")
            .header("Content-Type", "text/plain")
            .body("a=1"),
    )
    .await?;
    assert!(
        status == StatusCode::NOT_FOUND,
        "a bearer run takes any body type (got {status}): {body}"
    );
    for (name, headers) in [
        (
            "form post",
            &[
                ("Sec-Fetch-Site", "same-origin"),
                ("Sec-Fetch-Dest", "document"),
                ("Sec-Fetch-Mode", "navigate"),
            ][..],
        ),
        ("client without Fetch Metadata", &[][..]),
    ] {
        let mut req = client
            .post(format!("{run}?token=junk"))
            .header("Cookie", "token=SECRET_TOKEN")
            .header("Content-Type", "text/plain")
            .body("a=1");
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        let (status, body) = send(req).await?;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "a cookie run [{name}] with a junk ?token= must not use the cookie: {body}"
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
