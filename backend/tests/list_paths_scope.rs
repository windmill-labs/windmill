//! A token scoped to a path sees only the scripts and flows under it in the
//! path listings, not every path in the workspace.

use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

async fn get_json(port: u16, token: &str, route: &str) -> anyhow::Result<serde_json::Value> {
    let resp = reqwest::Client::new()
        .get(format!(
            "http://localhost:{port}/api/w/test-workspace/{route}"
        ))
        .bearer_auth(token)
        .send()
        .await?;
    assert_eq!(resp.status(), 200, "{route}: {}", resp.text().await?);
    Ok(resp.json().await?)
}

fn paths(v: &serde_json::Value) -> Vec<String> {
    let mut out: Vec<String> = v
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e.get("path").unwrap_or(e).as_str().unwrap().to_string())
        .collect();
    out.sort();
    out
}

#[sqlx::test(fixtures("base"))]
async fn test_list_paths_respects_token_path_scope(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;

    for (hash, path) in [(9001_i64, "f/allowed/a"), (9002, "f/other/b")] {
        sqlx::query(
            "INSERT INTO script (workspace_id, hash, path, summary, description, content,
                                 created_by, language, lock, dedicated_worker)
             VALUES ('test-workspace', $1, $2, '', '', 'export function main() {}',
                     'test-user', 'bun', '', true)",
        )
        .bind(hash)
        .bind(path)
        .execute(&db)
        .await?;
        sqlx::query(
            "INSERT INTO flow (workspace_id, path, summary, description, value, edited_by)
             VALUES ('test-workspace', $1, '', '', '{\"modules\": []}', 'test-user')",
        )
        .bind(path)
        .execute(&db)
        .await?;
    }
    for (token, scope) in [
        ("SCRIPTS_SCOPED", "scripts:read:f/allowed/*"),
        ("FLOWS_SCOPED", "flows:read:f/allowed/*"),
    ] {
        sqlx::query(
            "INSERT INTO token (token_hash, token_prefix, token, email, label, super_admin, scopes)
             VALUES (encode(sha256($1::bytea), 'hex'), left($1, 10), $1,
                     'test@windmill.dev', 'scoped', false, ARRAY[$2])",
        )
        .bind(token)
        .bind(scope)
        .execute(&db)
        .await?;
    }

    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    for route in ["scripts/list_paths", "scripts/list_dedicated_with_deps"] {
        assert_eq!(
            paths(&get_json(port, "SCRIPTS_SCOPED", route).await?),
            ["f/allowed/a"],
            "{route}"
        );
        assert_eq!(
            paths(&get_json(port, "SECRET_TOKEN", route).await?),
            ["f/allowed/a", "f/other/b"],
            "{route}"
        );
    }
    assert_eq!(
        paths(&get_json(port, "FLOWS_SCOPED", "flows/list_paths").await?),
        ["f/allowed/a"]
    );
    assert_eq!(
        paths(&get_json(port, "SECRET_TOKEN", "flows/list_paths").await?),
        ["f/allowed/a", "f/other/b"]
    );
    Ok(())
}
