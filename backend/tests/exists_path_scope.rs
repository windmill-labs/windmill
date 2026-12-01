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
                       'flows:read:f/allowed/*', 'apps:read:f/allowed/*'])",
    )
    .execute(&db)
    .await?;

    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let client = reqwest::Client::new();

    for route in [
        "schedules/exists",
        "scripts/exists/p",
        "flows/exists",
        "apps/exists",
    ] {
        for (path, expected) in [("f/allowed/item", 200), ("f/other/item", 403)] {
            let resp = client
                .get(format!(
                    "http://localhost:{port}/api/w/test-workspace/{route}/{path}"
                ))
                .bearer_auth("SCOPED_TOKEN")
                .send()
                .await?;
            assert_eq!(
                resp.status(),
                expected,
                "{route}/{path}: {}",
                resp.text().await?
            );
        }
    }
    Ok(())
}
