//! The shared UI store is workspace-wide, so reading its files needs a whole-domain
//! `apps:read`: the route layer lets any `apps:*:<path>` grant through.

use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

#[sqlx::test(fixtures("base"))]
async fn test_shared_ui_read_needs_whole_domain_apps_scope(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;

    sqlx::query(
        "INSERT INTO workspace_shared_ui (workspace_id, files, edited_by)
         VALUES ('test-workspace', '{\"ui/a.tsx\": \"export const a = 1\"}', 'test-user')",
    )
    .execute(&db)
    .await?;
    for (token, scope) in [
        ("PATH_READ_TOKEN", "apps:read:f/x/y"),
        ("PATH_WRITE_TOKEN", "apps:write:f/x/y"),
        ("APPS_READ_TOKEN", "apps:read"),
    ] {
        sqlx::query(
            "INSERT INTO token (token_hash, token_prefix, token, email, label, scopes)
             VALUES (encode(sha256($1::bytea), 'hex'), 'SCOPED_TOK', $1,
                     'test@windmill.dev', 'scoped', ARRAY[$2])",
        )
        .bind(token)
        .bind(scope)
        .execute(&db)
        .await?;
    }

    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let client = reqwest::Client::new();

    for route in ["get", "list"] {
        for (token, expected) in [
            ("PATH_READ_TOKEN", 403),
            ("PATH_WRITE_TOKEN", 403),
            ("APPS_READ_TOKEN", 200),
        ] {
            let resp = client
                .get(format!(
                    "http://localhost:{port}/api/w/test-workspace/shared_ui/{route}"
                ))
                .header("Authorization", format!("Bearer {token}"))
                .send()
                .await?;
            let status = resp.status().as_u16();
            let body = resp.text().await?;
            assert_eq!(status, expected, "{route} with {token}: {body}");
            if expected == 200 {
                assert!(body.contains("ui/a.tsx"), "{route}: {body}");
            }
        }
    }
    Ok(())
}
