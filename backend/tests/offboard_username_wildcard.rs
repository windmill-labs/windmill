//! Offboarding a user whose name holds `_` touches only that user's items.
//!
//! `_` is a valid username character and a LIKE wildcard, so `u/a_b/%` also matches `u/axb/`:
//! another user's schedules would be reassigned to run as the offboarding target.

use serde_json::{json, Value};
use sqlx::{Pool, Postgres};

use windmill_test_utils::*;

#[sqlx::test(fixtures("base"))]
async fn test_offboard_underscore_username_leaves_lookalike_user(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    sqlx::query(
        "INSERT INTO usr(workspace_id, email, username, is_admin, role) VALUES
            ('test-workspace', 'ab@windmill.dev', 'a_b', false, 'User'),
            ('test-workspace', 'axb@windmill.dev', 'axb', false, 'User')",
    )
    .execute(&db)
    .await?;
    for user in ["a_b", "axb"] {
        sqlx::query(
            "INSERT INTO schedule (workspace_id, path, edited_by, schedule, script_path, permissioned_as)
             VALUES ('test-workspace', $1, $2, '0 0 0 * * *', 'f/system/hello', $3)",
        )
        .bind(format!("u/{user}/sched"))
        .bind(user)
        .bind(format!("u/{user}"))
        .execute(&db)
        .await?;
    }

    let server = ApiServer::start(db.clone()).await?;
    let base = format!(
        "http://localhost:{}/api/w/test-workspace/users",
        server.addr.port()
    );
    let client = reqwest::Client::new();

    let preview: Value = client
        .get(format!("{base}/offboard_preview/a_b"))
        .bearer_auth("SECRET_TOKEN")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(
        preview["owned"]["schedules"],
        json!(["u/a_b/sched"]),
        "{preview}"
    );

    let resp = client
        .post(format!("{base}/offboard/a_b"))
        .bearer_auth("SECRET_TOKEN")
        .json(&json!({ "reassign_to": "u/test-user", "delete_user": false }))
        .send()
        .await?;
    assert_eq!(resp.status(), 200, "{}", resp.text().await?);

    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT path, permissioned_as FROM schedule WHERE workspace_id = 'test-workspace' ORDER BY path",
    )
    .fetch_all(&db)
    .await?;
    assert_eq!(
        rows,
        vec![
            ("u/axb/sched".to_string(), "u/axb".to_string()),
            ("u/test-user/sched".to_string(), "u/test-user".to_string()),
        ]
    );
    Ok(())
}
