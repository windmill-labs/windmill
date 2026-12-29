//! Pruning script versions on the cloud (`CLOUD_HOSTED`).
//!
//! One test in its own binary on purpose: `CLOUD_HOSTED` is read once into a `lazy_static`, so it
//! must be set before anything reads it and cannot be unset for a sibling test.

use serde_json::{json, Value};
use sqlx::{Pool, Postgres};

use windmill_test_utils::*;

/// Each path below runs its second version: the third has no lock yet, or failed to get one.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_prune_keeps_the_version_a_script_runs(db: Pool<Postgres>) -> anyhow::Result<()> {
    std::env::set_var("CLOUD_HOSTED", "true");
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let ws = format!(
        "http://localhost:{}/api/w/test-workspace/workspaces",
        server.addr.port()
    );
    let client = reqwest::Client::new();

    sqlx::query(
        "INSERT INTO script (workspace_id, hash, path, summary, description, content, created_by,
                             created_at, lock, lock_error_logs)
         SELECT 'test-workspace', hash, path, '', '', '', 'test-user',
                now() - interval '1 hour' + hash * interval '1 minute', lock, lock_error_logs
         FROM (VALUES
            (1, 'u/test-user/pending', '', NULL),
            (2, 'u/test-user/pending', '', NULL),
            (3, 'u/test-user/pending', NULL, NULL),
            (4, 'u/test-user/failed', '', NULL),
            (5, 'u/test-user/failed', '', NULL),
            (6, 'u/test-user/failed', NULL, 'no such package')
         ) AS v(hash, path, lock, lock_error_logs)",
    )
    .execute(&db)
    .await?;

    let quotas: Value = client
        .get(format!("{ws}/cloud_quotas"))
        .bearer_auth("SECRET_TOKEN")
        .send()
        .await?
        .json()
        .await?;
    assert_eq!(quotas["scripts"]["prunable"], 2, "{quotas}");

    let resp = client
        .post(format!("{ws}/prune_versions"))
        .bearer_auth("SECRET_TOKEN")
        .json(&json!({ "resource_type": "scripts" }))
        .send()
        .await?;
    assert!(resp.status().is_success(), "{}", resp.text().await?);

    let kept: Vec<i64> = sqlx::query_scalar(
        "SELECT hash FROM script WHERE workspace_id = 'test-workspace' ORDER BY hash",
    )
    .fetch_all(&db)
    .await?;
    assert_eq!(kept, vec![2, 3, 5, 6]);

    Ok(())
}
