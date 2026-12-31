use serde_json::json;
use sqlx::{Pool, Postgres};

use windmill_test_utils::*;

/// A parent's post-fork script starts in each new fork as `g/post_fork_script`, not as whoever
/// forks, so editing the script never runs code as a forking admin; one the fork lacks is
/// reported, not run, and the fork stands either way.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_post_fork_script_runs_as_its_group(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let base_url = format!(
        "http://localhost:{}/api/w/test-workspace/workspaces",
        server.addr.port()
    );
    let client = reqwest::Client::new();

    sqlx::query(
        "INSERT INTO script (workspace_id, hash, path, content, language, kind, created_by, schema,
             summary, description, lock, extra_perms)
         VALUES ('test-workspace', 1, 'u/test-user/setup', 'echo hi', 'bash', 'script', 'test-user',
             '{}', '', '', '', '{}')",
    )
    .execute(&db)
    .await?;

    let set_hook = |path: &'static str| {
        client
            .post(format!("{base_url}/edit_post_fork_script"))
            .header("Authorization", "Bearer SECRET_TOKEN")
            .json(&json!({ "path": path }))
            .send()
    };
    let fork = |id: &'static str| {
        client
            .post(format!("{base_url}/create_fork"))
            .header("Authorization", "Bearer SECRET_TOKEN_2")
            .json(&json!({ "id": id, "name": id }))
            .send()
    };

    let resp = set_hook("script/u/test-user/setup").await?;
    assert!(
        resp.status().is_success(),
        "setting: {}",
        resp.text().await?
    );
    let resp = fork("wm-fork-ran").await?;
    assert!(resp.status().is_success(), "fork: {}", resp.text().await?);

    let jobs: Vec<(String, String, Option<bool>, Vec<String>)> = sqlx::query_as(
        "SELECT j.runnable_path, j.permissioned_as, p.is_admin, j.labels
         FROM v2_job j LEFT JOIN job_perms p ON p.job_id = j.id
         WHERE j.workspace_id = 'wm-fork-ran'",
    )
    .fetch_all(&db)
    .await?;
    assert_eq!(
        jobs,
        vec![(
            "u/test-user/setup".to_string(),
            "g/post_fork_script".to_string(),
            Some(false),
            vec!["post_fork_script".to_string()],
        )]
    );

    // CE counts every live workspace against a cap of two.
    sqlx::query("UPDATE workspace SET deleted = true WHERE id = 'wm-fork-ran'")
        .execute(&db)
        .await?;
    let resp = set_hook("flow/u/test-user/missing").await?;
    assert!(
        resp.status().is_success(),
        "setting: {}",
        resp.text().await?
    );
    let resp = fork("wm-fork-missing").await?;
    let text = resp.text().await?;
    assert!(
        text.contains("Created forked workspace wm-fork-missing")
            && text.contains("is not in the fork"),
        "{text}"
    );
    let jobs: i64 =
        sqlx::query_scalar("SELECT count(*) FROM v2_job WHERE workspace_id = 'wm-fork-missing'")
            .fetch_one(&db)
            .await?;
    assert_eq!(jobs, 0);

    Ok(())
}
