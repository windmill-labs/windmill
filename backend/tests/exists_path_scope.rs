//! The `exists` endpoints must apply a token's path scope themselves: the route-level
//! scope check matches only the domain, so a path-scoped token could otherwise probe
//! for items at any path.

use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

#[sqlx::test(fixtures("base"))]
async fn test_exists_respects_token_path_scope(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    sqlx::query(
        "INSERT INTO token (token_hash, token_prefix, token, email, label, scopes)
         VALUES (encode(sha256('SCOPED_TOKEN'::bytea), 'hex'), 'SCOPED_TOK', 'SCOPED_TOKEN',
                 'test@windmill.dev', 'scoped',
                 ARRAY['schedules:read:f/allowed/*', 'scripts:read:f/allowed/*',
                       'flows:read:f/allowed/*', 'apps:read:f/allowed/*',
                       'variables:read:f/allowed/*', 'resources:read:f/allowed/*',
                       'folders:read:f/allowed'])",
    )
    .execute(&db)
    .await?;

    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let client = reqwest::Client::new();

    let mut cases = vec![
        ("folders/exists/allowed", 200),
        ("folders/exists/other", 403),
    ];
    let routes = [
        "schedules/exists",
        "scripts/exists/p",
        "flows/exists",
        "apps/exists",
        "variables/exists",
        "resources/exists",
    ];
    let urls: Vec<_> = routes
        .iter()
        .flat_map(|r| {
            [
                (format!("{r}/f/allowed/item"), 200),
                (format!("{r}/f/other/item"), 403),
            ]
        })
        .collect();
    cases.extend(urls.iter().map(|(u, s)| (u.as_str(), *s)));

    for (url, expected) in cases {
        let resp = client
            .get(format!(
                "http://localhost:{port}/api/w/test-workspace/{url}"
            ))
            .bearer_auth("SCOPED_TOKEN")
            .send()
            .await?;
        assert_eq!(resp.status(), expected, "{url}: {}", resp.text().await?);
    }
    Ok(())
}

/// App embed and guest tokens carry `resources:run`, which the route layer grants
/// `resources/exists`; the handler must keep honouring it, within its paths.
#[sqlx::test(fixtures("base"))]
async fn test_resource_exists_accepts_run_scope(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    for (token, scope) in [
        ("RUN_TOKEN", "resources:run"),
        ("RUN_PATH_TOKEN", "resources:run:f/allowed/*"),
    ] {
        sqlx::query(
            "INSERT INTO token (token_hash, token_prefix, token, email, label, scopes)
             VALUES (encode(sha256($1::bytea), 'hex'), left($1, 10), $1,
                     'test@windmill.dev', 'run', ARRAY[$2])",
        )
        .bind(token)
        .bind(scope)
        .execute(&db)
        .await?;
    }

    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let client = reqwest::Client::new();

    for (token, path, expected) in [
        ("RUN_TOKEN", "f/other/item", 200),
        ("RUN_PATH_TOKEN", "f/allowed/item", 200),
        ("RUN_PATH_TOKEN", "f/other/item", 403),
    ] {
        let resp = client
            .get(format!(
                "http://localhost:{port}/api/w/test-workspace/resources/exists/{path}"
            ))
            .bearer_auth(token)
            .send()
            .await?;
        assert_eq!(
            resp.status(),
            expected,
            "{token} {path}: {}",
            resp.text().await?
        );
    }
    Ok(())
}
