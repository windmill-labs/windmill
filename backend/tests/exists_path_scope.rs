//! The `*/exists/{path}` endpoints must honor a path-scoped token. The route layer only
//! checks the scope domain and action, so without the per-path check in each handler a
//! token confined to one folder could probe every path in the workspace.

use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

/// (scope domain, route, in-scope path, out-of-scope path, scope the latter requires)
const ROUTES: [(&str, &str, &str, &str, &str); 7] = [
    (
        "flows",
        "flows/exists",
        "f/allowed/v",
        "f/other/v",
        "f/other/v",
    ),
    (
        "scripts",
        "scripts/exists/p",
        "f/allowed/v",
        "f/other/v",
        "f/other/v",
    ),
    (
        "apps",
        "apps/exists",
        "f/allowed/v",
        "f/other/v",
        "f/other/v",
    ),
    (
        "resources",
        "resources/exists",
        "f/allowed/v",
        "f/other/v",
        "f/other/v",
    ),
    (
        "variables",
        "variables/exists",
        "f/allowed/v",
        "f/other/v",
        "f/other/v",
    ),
    (
        "schedules",
        "schedules/exists",
        "f/allowed/v",
        "f/other/v",
        "f/other/v",
    ),
    ("folders", "folders/exists", "allowed", "other", "f/other"),
];

async fn exists(port: u16, token: &str, route: &str, path: &str) -> anyhow::Result<(u16, String)> {
    let resp = reqwest::Client::new()
        .get(format!(
            "http://localhost:{port}/api/w/test-workspace/{route}/{path}"
        ))
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .await?;
    Ok((resp.status().as_u16(), resp.text().await?))
}

#[sqlx::test(fixtures("base"))]
async fn test_exists_endpoints_enforce_path_scope(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;

    for path in ["f/allowed/v", "f/other/v"] {
        sqlx::query(
            "INSERT INTO variable (workspace_id, path, value, is_secret, description)
             VALUES ('test-workspace', $1, 'x', false, '')",
        )
        .bind(path)
        .execute(&db)
        .await?;
    }
    let scopes: Vec<String> = ROUTES
        .iter()
        .map(|(domain, ..)| format!("{domain}:read:f/allowed/*"))
        .collect();
    sqlx::query(
        "INSERT INTO token (token_hash, token_prefix, token, email, label, scopes)
         VALUES (encode(sha256('SCOPED_TOKEN'::bytea), 'hex'), 'SCOPED_TOK', 'SCOPED_TOKEN',
                 'test@windmill.dev', 'scoped', $1)",
    )
    .bind(&scopes)
    .execute(&db)
    .await?;
    // App embed and guest tokens reach resource metadata through `resources:run`.
    sqlx::query(
        "INSERT INTO token (token_hash, token_prefix, token, email, label, scopes)
         VALUES (encode(sha256('RUN_TOKEN'::bytea), 'hex'), 'RUN_TOKEN_', 'RUN_TOKEN',
                 'test@windmill.dev', 'run', ARRAY['resources:run:f/allowed/*'])",
    )
    .execute(&db)
    .await?;

    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    for (domain, route, inside, outside, required) in ROUTES {
        let (status, body) = exists(port, "SCOPED_TOKEN", route, inside).await?;
        assert_eq!(status, 200, "{route} in scope: {body}");
        let expected = if domain == "variables" {
            "true"
        } else {
            "false"
        };
        assert_eq!(body, expected, "{route} in scope");

        let (status, body) = exists(port, "SCOPED_TOKEN", route, outside).await?;
        assert_eq!(status, 403, "{route} out of scope: {body}");
        assert!(
            body.contains(&format!("Required scope: {domain}:read:{required}")),
            "{route} out of scope: {body}"
        );
    }

    let (status, body) = exists(port, "RUN_TOKEN", "resources/exists", "f/allowed/v").await?;
    assert_eq!((status, body.as_str()), (200, "false"), "run in scope");
    let (status, body) = exists(port, "RUN_TOKEN", "resources/exists", "f/other/v").await?;
    assert_eq!(status, 403, "run out of scope: {body}");
    Ok(())
}
