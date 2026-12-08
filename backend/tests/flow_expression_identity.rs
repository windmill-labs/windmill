use serde_json::json;
use sqlx::{Pool, Postgres};
use windmill_common::{flows::FlowValue, jobs::JobPayload};
use windmill_test_utils::*;

/// A step that runs on behalf of someone else does not lend its identity to the flow: the
/// expressions evaluated after it still run as the flow.
#[cfg(feature = "quickjs")]
#[sqlx::test(fixtures("base"))]
async fn test_flow_expressions_run_as_the_flow(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    set_jwt_secret().await;
    sqlx::raw_sql(
        "INSERT INTO variable (workspace_id, path, value, is_secret, description)
            VALUES ('test-workspace', 'u/test-user/secret', 'x', false, '');
         INSERT INTO script (workspace_id, created_by, content, schema, summary, description,
            path, hash, language, lock, kind, on_behalf_of)
         VALUES ('test-workspace', 'test-user', 'echo 1', '{}', '', '', 'u/test-user/obo', 7272,
            'bash', '', 'script', 'u/test-user')",
    )
    .execute(&db)
    .await?;
    let server = ApiServer::start(db.clone()).await?;

    let value: FlowValue = serde_json::from_value(json!({ "modules": [
        { "id": "a", "value": { "type": "script", "path": "u/test-user/obo", "input_transforms": {} } },
        { "id": "b", "value": {
            "type": "forloopflow",
            "iterator": { "type": "javascript", "expr": "[variable('u/test-user/secret')]" },
            "skip_failures": false,
            "modules": [{ "id": "c", "value": { "type": "identity" } }],
        } },
    ] }))?;
    let flow = RunJob::from(JobPayload::RawFlow { value, path: None, restarted_from: None })
        .as_user("test-user-2", "test2@windmill.dev")
        .run_until_complete(&db, false, server.addr.port())
        .await;

    let result = flow.json_result().unwrap_or_default().to_string();
    assert!(
        !flow.success && result.contains("Not authorized"),
        "{result}"
    );
    Ok(())
}

/// Nor does a step restrict the flow with its own token scopes.
#[cfg(feature = "quickjs")]
#[sqlx::test(fixtures("base"))]
async fn test_flow_expressions_keep_the_flow_scopes(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    set_jwt_secret().await;
    sqlx::raw_sql(
        "INSERT INTO variable (workspace_id, path, value, is_secret, description)
            VALUES ('test-workspace', 'u/test-user-2/v', 'x', false, '');
         INSERT INTO script (workspace_id, created_by, content, schema, summary, description,
            path, hash, language, lock, kind, job_token_scopes)
         VALUES ('test-workspace', 'test-user', 'echo 1', '{}', '', '', 'f/x/no_api', 7273,
            'bash', '', 'script', '{}')",
    )
    .execute(&db)
    .await?;
    let server = ApiServer::start(db.clone()).await?;

    let value: FlowValue = serde_json::from_value(json!({ "modules": [
        { "id": "a", "value": { "type": "script", "path": "f/x/no_api", "input_transforms": {} } },
        { "id": "b", "value": {
            "type": "forloopflow",
            "iterator": { "type": "javascript", "expr": "[variable('u/test-user-2/v')]" },
            "skip_failures": false,
            "modules": [{ "id": "c", "value": { "type": "identity" } }],
        } },
    ] }))?;
    let flow = RunJob::from(JobPayload::RawFlow { value, path: None, restarted_from: None })
        .as_user("test-user-2", "test2@windmill.dev")
        .run_until_complete(&db, false, server.addr.port())
        .await;

    assert!(flow.success, "{}", flow.json_result().unwrap_or_default());
    Ok(())
}
