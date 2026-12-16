//! What a job writes into apps and drafts. A job runs as some user; when someone else started it
//! (rather than that user, or a schedule or trigger that user last edited), it gets no write to
//! that user's drafts, and an app version it deploys is recorded as made by its starter, which
//! is what the editor and the viewer read to decide whether to ask before running it.
//!
//! Users from the `base` fixture:
//!   test-user   (admin,     token SECRET_TOKEN)
//!   test-user-2 (developer, token SECRET_TOKEN_2)

use serde_json::{json, Value};
use sqlx::{Pool, Postgres};
use uuid::Uuid;
use windmill_common::auth::create_jwt_token;
use windmill_common::db::Authed;
use windmill_test_utils::*;

/// A token for a running job of `started_by`, acting as `username`, started by the schedule at
/// `schedule` when given.
async fn job_token(
    db: &Pool<Postgres>,
    started_by: &str,
    username: &str,
    email: &str,
    is_admin: bool,
    schedule: Option<&str>,
) -> anyhow::Result<String> {
    windmill_common::jwt::JWT_SECRET.store(std::sync::Arc::new("test-secret".to_string()));
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO v2_job
            (id, workspace_id, kind, runnable_path, created_by, permissioned_as, trigger, trigger_kind)
         VALUES ($1, 'test-workspace', 'preview', 'u/test-user/deployer', $2, $3, $4,
            CASE WHEN $4::text IS NULL THEN NULL ELSE 'schedule'::job_trigger_kind END)",
    )
    .bind(id)
    .bind(started_by)
    .bind(format!("u/{username}"))
    .bind(schedule)
    .execute(db)
    .await?;
    sqlx::query(
        "INSERT INTO v2_job_queue (id, workspace_id, scheduled_for, running)
         VALUES ($1, 'test-workspace', now(), true)",
    )
    .bind(id)
    .execute(db)
    .await?;
    let authed = Authed {
        email: email.to_string(),
        username: username.to_string(),
        is_admin,
        is_operator: false,
        groups: vec![],
        folders: vec![],
        scopes: None,
        token_prefix: None,
        mcp_client: None,
        capabilities: None,
    };
    Ok(create_jwt_token(authed, "test-workspace", 3600, Some(id), None, None, None).await?)
}

#[sqlx::test(fixtures("base"))]
async fn drafts_are_not_written_by_another_users_job(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let base = format!("http://localhost:{port}/api/w/test-workspace/drafts");
    let client = reqwest::Client::new();
    let path = "app/u/test-user-2/mine";
    let others = job_token(
        &db,
        "test-user",
        "test-user-2",
        "test2@windmill.dev",
        false,
        None,
    )
    .await?;
    let own = job_token(
        &db,
        "test-user-2",
        "test-user-2",
        "test2@windmill.dev",
        false,
        None,
    )
    .await?;

    let write = |token: String, value: Value| {
        client
            .post(format!("{base}/update/{path}"))
            .bearer_auth(token)
            .json(&json!({ "value": value, "force": true }))
            .send()
    };

    let resp = write(others.clone(), json!({ "summary": "from a job" })).await?;
    assert_eq!(resp.status(), 403, "{}", resp.text().await?);

    let resp = write(own, json!({ "summary": "from my job" })).await?;
    assert_eq!(resp.status(), 200, "{}", resp.text().await?);

    let resp = write("SECRET_TOKEN_2".to_string(), json!({ "summary": "mine" })).await?;
    assert_eq!(resp.status(), 200, "{}", resp.text().await?);

    // Discarding stays open to any job: it writes no content.
    let resp = write(others, Value::Null).await?;
    assert_eq!(resp.status(), 200, "{}", resp.text().await?);

    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn a_version_a_job_deploys_is_made_by_its_starter(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let ws = format!("http://localhost:{port}/api/w/test-workspace");
    let client = reqwest::Client::new();

    // Schedules test-user and test-user-2 last edited, both running as test-user.
    for (path, edited_by) in [
        ("u/test-user/own_sched", "test-user"),
        ("u/test-user/other_sched", "test-user-2"),
    ] {
        sqlx::query(
            "INSERT INTO schedule (workspace_id, path, edited_by, schedule, script_path, permissioned_as)
             VALUES ('test-workspace', $1, $2, '0 0 * * * *', 'u/test-user/deployer', 'u/test-user')",
        )
        .bind(path)
        .bind(edited_by)
        .execute(&db)
        .await?;
    }
    let as_test_user = |started_by: &'static str, schedule: Option<&'static str>| {
        job_token(
            &db,
            started_by,
            "test-user",
            "test@windmill.dev",
            true,
            schedule,
        )
    };
    let started_by_other = as_test_user("test-user-2", None).await?;
    let own = as_test_user("test-user", None).await?;
    let own_schedule = as_test_user("schedule-own", Some("u/test-user/own_sched")).await?;
    let other_schedule = as_test_user("schedule-other", Some("u/test-user/other_sched")).await?;

    for (path, token, made_by) in [
        ("u/test-user/from_other", started_by_other, "test-user-2"),
        ("u/test-user/from_own", own, "test-user"),
        ("u/test-user/from_own_schedule", own_schedule, "test-user"),
        (
            "u/test-user/from_other_schedule",
            other_schedule,
            "schedule-other",
        ),
    ] {
        let resp = client
            .post(format!("{ws}/apps/create"))
            .bearer_auth(token)
            .json(&json!({
                "path": path,
                "summary": "",
                "value": { "grid": [] },
                "policy": { "execution_mode": "publisher" }
            }))
            .send()
            .await?;
        assert!(resp.status().is_success(), "{}", resp.text().await?);

        let created_by: String = sqlx::query_scalar(
            "SELECT av.created_by FROM app_version av JOIN app ON app.id = av.app_id
             WHERE app.path = $1 AND app.workspace_id = 'test-workspace'",
        )
        .bind(path)
        .fetch_one(&db)
        .await?;
        assert_eq!(created_by, made_by, "{path}");

        let trust: Value = client
            .get(format!("{ws}/apps/editor_trust/p/{path}"))
            .bearer_auth("SECRET_TOKEN")
            .send()
            .await?
            .json()
            .await?;
        assert_eq!(
            trust["trust_prompt"].is_null(),
            made_by == "test-user",
            "{path}: {trust}"
        );
    }

    Ok(())
}
