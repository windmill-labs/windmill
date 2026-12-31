use serde_json::json;
use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

const LIBRARY: &str = "-- macros\nCREATE OR REPLACE MACRO pct(a, b) AS 100.0 * a / b;\n";

async fn deploy(
    port: u16,
    token: &str,
    path: &str,
    content: &str,
) -> anyhow::Result<(u16, String)> {
    let resp = reqwest::Client::new()
        .post(format!(
            "http://localhost:{port}/api/w/test-workspace/scripts/create"
        ))
        .header("Authorization", format!("Bearer {token}"))
        .json(&json!({
            "path": path,
            "summary": "",
            "description": "",
            "content": content,
            "language": "duckdb",
        }))
        .send()
        .await?;
    Ok((resp.status().as_u16(), resp.text().await?))
}

/// A macro library deploys only for workspace admins and members of wm_macros; a DuckDB script
/// without a `// macros` section deploys for any member.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_macro_library_deploys_for_publishers_only(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let (status, body) = deploy(port, "SECRET_TOKEN_2", "u/test-user-2/lib", LIBRARY).await?;
    assert_eq!(status, 403, "{body}");
    assert!(body.contains("wm_macros"), "{body}");

    let (status, body) = deploy(port, "SECRET_TOKEN_2", "u/test-user-2/plain", "SELECT 1;").await?;
    assert_eq!(status, 201, "{body}");

    sqlx::query(
        "INSERT INTO group_ (workspace_id, name, summary, extra_perms) \
         VALUES ('test-workspace', 'wm_macros', '', '{}') ON CONFLICT DO NOTHING",
    )
    .execute(&db)
    .await?;
    sqlx::query(
        "INSERT INTO usr_to_group (workspace_id, group_, usr) \
         VALUES ('test-workspace', 'wm_macros', 'test-user-3')",
    )
    .execute(&db)
    .await?;
    // A token's groups are cached once read, so the member here is one not yet seen.
    let (status, body) = deploy(port, "SECRET_TOKEN_3", "u/test-user-3/lib", LIBRARY).await?;
    assert_eq!(status, 201, "{body}");

    let allowed: bool = sqlx::query_scalar(
        "SELECT publisher_allowed FROM macro_definition \
         WHERE workspace_id = 'test-workspace' AND name = 'pct'",
    )
    .fetch_one(&db)
    .await?;
    assert!(allowed);
    Ok(())
}
