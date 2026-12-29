//! A role limited to composing names only scripts its user can read, and read access left on a
//! retired version does not stand in for the live one. Its own file because roles are cached per
//! process, and other tests need this user to stay a developer.

use serde_json::json;
use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

#[sqlx::test(fixtures("base"))]
async fn a_builder_cannot_name_a_script_readable_only_through_a_retired_version(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    sqlx::raw_sql(
        r#"UPDATE workspace_settings SET role_overrides = '{
             "operator": {"capabilities": {"flows": "compose"}}
           }' WHERE workspace_id = 'test-workspace';
           UPDATE usr SET operator = true WHERE username = 'test-user-2';
           INSERT INTO folder (workspace_id, name, display_name, owners, extra_perms) VALUES
             ('test-workspace', 'closed', 'closed', '{u/test-user}', '{"u/test-user": true}');
           INSERT INTO script (workspace_id, created_by, content, schema, summary, description, path, hash, language, lock, archived, deleted, extra_perms, created_at) VALUES
             ('test-workspace', 'test-user', 'echo', '{}', '', '', 'f/closed/shared', 4201, 'bash', '', false, false, '{"u/test-user-2": false}', now()),
             ('test-workspace', 'test-user', '', '{}', '', '', 'f/closed/deleted', 4202, 'bash', '', true, true, '{"u/test-user-2": false}', now() - interval '1 day'),
             ('test-workspace', 'test-user', 'echo', '{}', '', '', 'f/closed/deleted', 4203, 'bash', '', false, false, '{}', now()),
             ('test-workspace', 'test-user', 'echo', '{}', '', '', 'f/closed/archived', 4204, 'bash', '', true, false, '{"u/test-user-2": false}', now() - interval '1 day'),
             ('test-workspace', 'test-user', 'echo', '{}', '', '', 'f/closed/archived', 4205, 'bash', '', false, false, '{}', now());"#,
    )
    .execute(&db)
    .await?;
    let server = ApiServer::start(db.clone()).await?;
    let url = format!(
        "http://localhost:{}/api/w/test-workspace/flows/create",
        server.addr.port()
    );
    for (name, expected) in [("shared", 201), ("deleted", 403), ("archived", 403)] {
        let body = json!({"path": format!("u/test-user-2/{name}"), "summary": "",
            "value": {"modules": [{"id": "a", "value": {"type": "script",
                "path": format!("f/closed/{name}"), "input_transforms": {}}}]}});
        let resp = reqwest::Client::new()
            .post(&url)
            .bearer_auth("SECRET_TOKEN_2")
            .json(&body)
            .send()
            .await?;
        let (status, text) = (resp.status().as_u16(), resp.text().await?);
        assert_eq!(status, expected, "{name}: {text}");
        assert!(
            expected == 201 || text.contains("not readable by you"),
            "{name}: {text}"
        );
    }
    Ok(())
}
