use serde_json::json;
use sqlx::{Pool, Postgres};

use windmill_test_utils::*;

/// A fork carries each version's deployment message, re-keyed to the fork's own flow and app
/// version ids, and the newest version of each resource under its number, author and date.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_fork_copies_messages_and_newest_resource_version(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let base_url = format!("http://localhost:{}/api", server.addr.port());

    sqlx::query(
        "WITH s AS (
            INSERT INTO script (workspace_id, hash, path, summary, description, content, created_by)
            VALUES ('test-workspace', 4242, 'u/test-user/s', '', '', 'x', 'test-user')
            RETURNING hash
         ), f AS (
            INSERT INTO flow (workspace_id, path, summary, description, value, edited_by)
            VALUES ('test-workspace', 'u/test-user/f', '', '', '{}', 'test-user')
         ), fv AS (
            INSERT INTO flow_version (workspace_id, path, value, created_by, created_at)
            VALUES ('test-workspace', 'u/test-user/f', '{}', 'test-user', now() - interval '1 minute'),
                   ('test-workspace', 'u/test-user/f', '{}', 'test-user', now())
            RETURNING id
         ), a AS (
            INSERT INTO app (workspace_id, path, summary, policy, versions)
            VALUES ('test-workspace', 'u/test-user/a', '', '{}', '{}')
            RETURNING id
         ), av AS (
            INSERT INTO app_version (app_id, value, created_by)
            SELECT id, '{}'::json, 'test-user' FROM a
            RETURNING id
         )
         INSERT INTO deployment_metadata (workspace_id, path, script_hash, flow_version, app_version, deployment_msg)
         SELECT 'test-workspace', 'u/test-user/s', hash, NULL::bigint, NULL::bigint, 'script msg' FROM s
         UNION ALL SELECT 'test-workspace', 'u/test-user/f', NULL, id, NULL, 'flow msg ' || id FROM fv
         UNION ALL SELECT 'test-workspace', 'u/test-user/a', NULL, NULL, id, 'app msg' FROM av",
    )
    .execute(&db)
    .await?;
    sqlx::query(
        "UPDATE flow SET versions = (SELECT array_agg(id ORDER BY id) FROM flow_version
                                     WHERE workspace_id = 'test-workspace' AND path = 'u/test-user/f')
         WHERE workspace_id = 'test-workspace' AND path = 'u/test-user/f'",
    )
    .execute(&db)
    .await?;
    sqlx::query(
        "UPDATE app SET versions = (SELECT array_agg(id) FROM app_version WHERE app_id = app.id)
         WHERE workspace_id = 'test-workspace' AND path = 'u/test-user/a'",
    )
    .execute(&db)
    .await?;
    // Each write records a version. The second is given another author than the resource's creator,
    // the only name the resource row itself holds.
    sqlx::raw_sql(
        "INSERT INTO resource (workspace_id, path, value, resource_type, extra_perms, created_by)
         VALUES ('test-workspace', 'u/test-user/r', '{\"v\": 1}', 'any', '{}', 'test-user');
         UPDATE resource SET value = '{\"v\": 2}'
         WHERE workspace_id = 'test-workspace' AND path = 'u/test-user/r';
         UPDATE resource_version SET created_by = 'test-user-2'
         WHERE workspace_id = 'test-workspace' AND path = 'u/test-user/r' AND version = 2;",
    )
    .execute(&db)
    .await?;

    let resp = reqwest::Client::new()
        .post(format!(
            "{base_url}/w/test-workspace/workspaces/create_fork"
        ))
        .header("Authorization", "Bearer SECRET_TOKEN")
        .json(&json!({ "id": "wm-fork-hist", "name": "Fork", "color": "#0000ff" }))
        .send()
        .await?;
    assert!(
        resp.status().is_success(),
        "creating the fork: {}",
        resp.text().await?
    );

    // Each flow message must name the fork's version at the same position as the parent's.
    let flow_msgs: Vec<(String, bool)> = sqlx::query_as(
        "SELECT dm.deployment_msg, dm.flow_version = f.versions[n.i]
         FROM flow f
         CROSS JOIN generate_series(1, 2) AS n(i)
         JOIN flow pf ON pf.workspace_id = 'test-workspace' AND pf.path = f.path
         JOIN deployment_metadata dm ON dm.workspace_id = f.workspace_id
             AND dm.deployment_msg = 'flow msg ' || pf.versions[n.i]
         WHERE f.workspace_id = 'wm-fork-hist' AND f.path = 'u/test-user/f'
         ORDER BY n.i",
    )
    .fetch_all(&db)
    .await?;
    assert_eq!(flow_msgs.len(), 2, "{flow_msgs:?}");
    assert!(flow_msgs.iter().all(|(_, same)| *same), "{flow_msgs:?}");

    let other_msgs: Vec<String> = sqlx::query_scalar(
        "SELECT dm.deployment_msg FROM deployment_metadata dm
         LEFT JOIN script s ON s.workspace_id = dm.workspace_id AND s.hash = dm.script_hash
         LEFT JOIN app a ON a.workspace_id = dm.workspace_id
             AND dm.app_version = a.versions[array_upper(a.versions, 1)]
         WHERE dm.workspace_id = 'wm-fork-hist' AND (s.hash IS NOT NULL OR a.id IS NOT NULL)
         ORDER BY 1",
    )
    .fetch_all(&db)
    .await?;
    assert_eq!(other_msgs, vec!["app msg", "script msg"]);

    let resource_versions: Vec<(i64, String, bool)> = sqlx::query_as(
        "SELECT f.version, f.created_by, (f.value, f.created_at) = (p.value, p.created_at)
         FROM resource_version f
         JOIN resource_version p ON p.workspace_id = 'test-workspace' AND p.path = f.path
         WHERE f.workspace_id = 'wm-fork-hist' AND p.version = 2",
    )
    .fetch_all(&db)
    .await?;
    assert_eq!(
        resource_versions,
        vec![(2, "test-user-2".to_string(), true)]
    );

    Ok(())
}
