use serde_json::{json, Value};
use sqlx::{Pool, Postgres};

use windmill_test_utils::*;

/// A fork carries the deployment message of each version it holds, and the newest version of each
/// resource under its number, author and date.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_fork_copies_messages_and_newest_resource_version(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let base_url = format!("http://localhost:{}/api/w", server.addr.port());
    let client = reqwest::Client::new();

    // The flow and the app were renamed after these messages, and one of the flow's was then edited.
    sqlx::raw_sql(
        "INSERT INTO script (workspace_id, hash, path, summary, description, content, created_by)
         VALUES ('test-workspace', 4242, 'u/test-user/s', '', '', 'x', 'test-user');
         INSERT INTO flow (workspace_id, path, summary, description, value, edited_by, versions)
         VALUES ('test-workspace', 'u/test-user/f', '', '', '{}', 'test-user', '{1001, 1002}');
         INSERT INTO flow_version (id, workspace_id, path, value, created_by, created_at)
         VALUES (1001, 'test-workspace', 'u/test-user/f', '{}', 'test-user', now() - interval '1 minute'),
                (1002, 'test-workspace', 'u/test-user/f', '{}', 'test-user', now());
         INSERT INTO app (id, workspace_id, path, summary, policy, versions)
         VALUES (1001, 'test-workspace', 'u/test-user/a', '', '{}', '{1001}');
         INSERT INTO app_version (id, app_id, value, created_by)
         VALUES (1001, 1001, '{}', 'test-user');
         INSERT INTO deployment_metadata (workspace_id, path, script_hash, flow_version, app_version, deployment_msg)
         VALUES ('test-workspace', 'u/test-user/s', 4242, NULL, NULL, 'script msg'),
                ('test-workspace', 'u/test-user/f_old', NULL, 1001, NULL, 'flow msg 1'),
                ('test-workspace', 'u/test-user/f_old', NULL, 1002, NULL, 'flow msg 2'),
                ('test-workspace', 'u/test-user/f', NULL, 1001, NULL, 'flow msg 1 edited'),
                ('test-workspace', 'u/test-user/a_old', NULL, NULL, 1001, 'app msg');",
    )
    .execute(&db)
    .await?;
    // Each write of a resource records a version. `r` was last edited by someone other than its
    // creator, and the newest version of `unversioned_edit` describes a value it no longer has.
    sqlx::raw_sql(
        "INSERT INTO resource (workspace_id, path, value, resource_type, extra_perms, created_by)
         VALUES ('test-workspace', 'u/test-user/r', '{\"v\": 1}', 'any', '{}', 'test-user'),
                ('test-workspace', 'u/test-user/unversioned_edit', '{\"v\": 2}', 'any', '{}', 'test-user');
         UPDATE resource SET value = '{\"v\": 2}'
         WHERE workspace_id = 'test-workspace' AND path = 'u/test-user/r';
         UPDATE resource_version SET created_by = 'test-user-2'
         WHERE workspace_id = 'test-workspace' AND path = 'u/test-user/r' AND version = 2;
         UPDATE resource_version SET created_by = 'test-user-2', value = '{\"v\": 1}', version = 5
         WHERE workspace_id = 'test-workspace' AND path = 'u/test-user/unversioned_edit';",
    )
    .execute(&db)
    .await?;

    let resp = client
        .post(format!("{base_url}/test-workspace/workspaces/create_fork"))
        .header("Authorization", "Bearer SECRET_TOKEN")
        .json(&json!({ "id": "wm-fork-hist", "name": "Fork", "color": "#0000ff" }))
        .send()
        .await?;
    assert!(
        resp.status().is_success(),
        "creating the fork: {}",
        resp.text().await?
    );

    for (history, expected) in [
        ("scripts/history/p/u/test-user/s", vec!["script msg"]),
        (
            "flows/history/p/u/test-user/f",
            vec!["flow msg 2", "flow msg 1 edited"],
        ),
        ("apps/history/p/u/test-user/a", vec!["app msg"]),
    ] {
        let versions: Vec<Value> = client
            .get(format!("{base_url}/wm-fork-hist/{history}"))
            .header("Authorization", "Bearer SECRET_TOKEN")
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let messages: Vec<_> = versions.iter().map(|v| &v["deployment_msg"]).collect();
        assert_eq!(messages, expected, "{history}");
    }
    // Editing a message writes under the item's current path: under another one, the copied row
    // stays and the version is listed twice.
    let paths: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT path FROM deployment_metadata WHERE workspace_id = 'wm-fork-hist' ORDER BY 1",
    )
    .fetch_all(&db)
    .await?;
    assert_eq!(paths, ["u/test-user/a", "u/test-user/f", "u/test-user/s"]);

    let resource_versions: Vec<(String, i64, String, Value, bool)> = sqlx::query_as(
        "SELECT f.path, f.version, f.created_by, f.value, f.created_at = (
             SELECT max(p.created_at) FROM resource_version p
             WHERE p.workspace_id = 'test-workspace' AND p.path = f.path)
         FROM resource_version f
         WHERE f.workspace_id = 'wm-fork-hist' ORDER BY f.path, f.version",
    )
    .fetch_all(&db)
    .await?;
    let version = |path: &str, number, author: &str, parents_date| {
        (
            path.to_string(),
            number,
            author.to_string(),
            json!({ "v": 2 }),
            parents_date,
        )
    };
    assert_eq!(
        resource_versions,
        [
            version("u/test-user/r", 2, "test-user-2", true),
            version("u/test-user/unversioned_edit", 1, "test-user", false),
        ]
    );

    Ok(())
}
