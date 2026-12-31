//! A Viewer app runs a script or flow its policy does not declare only if the caller can read it,
//! as `/jobs/run/p` does, and for a scoped token only with the `jobs:run` scope `/jobs/run/p`
//! requires. An undeclared agent likewise takes the `jobs:run:agents` scope `/jobs/run/agent`
//! requires.

use serde_json::json;
use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

const OP: &str = "OPERATOR_TOKEN";

#[sqlx::test(fixtures("base"))]
async fn an_undeclared_path_is_resolved_with_the_callers_rls(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let ws = format!("http://localhost:{port}/api/w/test-workspace");

    sqlx::raw_sql(
        r#"INSERT INTO password(email, password_hash, login_type, super_admin, verified, name)
            VALUES ('op@windmill.dev', 'x', 'password', false, true, 'Op');
         INSERT INTO usr(workspace_id, email, username, is_admin, operator, role)
            VALUES ('test-workspace', 'op@windmill.dev', 'op', false, true, 'Operator');
         INSERT INTO token(token_hash, token_prefix, token, email, label, super_admin)
            VALUES (encode(sha256('OPERATOR_TOKEN'::bytea), 'hex'), 'OPERATOR_T', 'OPERATOR_TOKEN',
                    'op@windmill.dev', 'op', false);
         INSERT INTO folder (workspace_id, name, display_name, owners, extra_perms, created_by)
            VALUES ('test-workspace', 'restricted', 'restricted', '{"u/test-user"}', '{}', 'test-user'),
                   ('test-workspace', 'shared', 'shared', '{"u/test-user"}', '{"u/op": false}', 'test-user');
         INSERT INTO script (workspace_id, created_by, content, schema, summary, description, path,
                             hash, language, lock, kind, extra_perms)
            VALUES ('test-workspace', 'test-user', 'export function main() { return 1 }', '{}', '', '',
                    'f/restricted/x', 990001, 'bun', '', 'script', '{}'),
                   ('test-workspace', 'test-user', 'export function main() { return 1 }', '{}', '', '',
                    'f/shared/x', 990002, 'bun', '', 'script', '{}');
         INSERT INTO flow (workspace_id, path, summary, description, value, edited_by, edited_at,
                           schema, extra_perms, versions)
            VALUES ('test-workspace', 'f/restricted/fl', '', '', '{"modules":[]}', 'test-user', NOW(),
                    '{}', '{}', ARRAY[990003::bigint]),
                   ('test-workspace', 'f/shared/fl', '', '', '{"modules":[]}', 'test-user', NOW(),
                    '{}', '{}', ARRAY[990005::bigint]);
         INSERT INTO flow_version (id, workspace_id, path, value, schema, created_by, created_at)
            VALUES (990003, 'test-workspace', 'f/restricted/fl', '{"modules":[]}', '{}', 'test-user', NOW()),
                   (990005, 'test-workspace', 'f/shared/fl', '{"modules":[]}', '{}', 'test-user', NOW());
         INSERT INTO app (id, workspace_id, path, summary, policy, versions)
            VALUES (990004, 'test-workspace', 'u/test-user/vapp', '',
                    '{"execution_mode": "viewer", "triggerables_v2": {}}'::jsonb, '{}');"#,
    )
    .execute(&db)
    .await?;

    let client = reqwest::Client::new();
    let run = |path: &'static str| {
        let (ws, client) = (ws.clone(), client.clone());
        async move {
            let resp = client
                .post(format!("{ws}/apps_u/execute_component/u/test-user/vapp"))
                .bearer_auth(OP)
                .json(&json!({ "component": "a", "path": path, "args": {} }))
                .send()
                .await
                .unwrap();
            (resp.status(), resp.text().await.unwrap())
        }
    };

    for path in ["script/f/restricted/x", "flow/f/restricted/fl"] {
        let (status, body) = run(path).await;
        assert!(
            status == 401 && body.contains("not authorized to access"),
            "{path}: {status} {body}"
        );
    }
    for path in ["script/f/shared/x", "flow/f/shared/fl"] {
        let (status, body) = run(path).await;
        assert!(status.is_success(), "{path}: {status} {body}");
    }
    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn an_undeclared_path_takes_the_run_scope_of_a_direct_run(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let ws = format!(
        "http://localhost:{}/api/w/test-workspace",
        server.addr.port()
    );
    sqlx::raw_sql(
        r#"INSERT INTO script (workspace_id, created_by, content, schema, summary, description, path,
                             hash, language, lock, kind, extra_perms)
            VALUES ('test-workspace', 'test-user', 'export function main() { return 1 }', '{}', '', '',
                    'u/test-user/declared', 990011, 'bun', '', 'script', '{}'),
                   ('test-workspace', 'test-user', 'export function main() { return 1 }', '{}', '', '',
                    'u/test-user/other', 990012, 'bun', '', 'script', '{}');
         INSERT INTO app (id, workspace_id, path, summary, policy, versions)
            VALUES (990013, 'test-workspace', 'u/test-user/vapp2', '',
                    '{"execution_mode": "viewer", "triggerables_v2":
                      {"a:script/u/test-user/declared": {"static_inputs": {}, "one_of_inputs": {}}}}'::jsonb,
                    '{}');"#,
    )
    .execute(&db)
    .await?;

    let client = reqwest::Client::new();
    let mint = |scopes: serde_json::Value| {
        let (ws, client) = (ws.clone(), client.clone());
        async move {
            client
                .post(ws.replace("/w/test-workspace", "/users/tokens/create"))
                .bearer_auth("SECRET_TOKEN")
                .json(&json!({ "label": "scoped", "scopes": scopes }))
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap()
        }
    };
    let app_only = mint(json!(["apps:run:u/test-user/vapp2"])).await;
    let with_run = mint(json!([
        "apps:run:u/test-user/vapp2",
        "jobs:run:scripts:u/test-user/other"
    ]))
    .await;
    let run = |token: String, path: &'static str| {
        let (ws, client) = (ws.clone(), client.clone());
        async move {
            client
                .post(format!("{ws}/apps_u/execute_component/u/test-user/vapp2"))
                .bearer_auth(token)
                .json(&json!({ "component": "a", "path": path, "args": {} }))
                .send()
                .await
                .unwrap()
                .status()
        }
    };
    assert!(run(app_only.clone(), "script/u/test-user/declared")
        .await
        .is_success());
    assert_eq!(run(app_only, "script/u/test-user/other").await, 403);
    assert!(run(with_run, "script/u/test-user/other").await.is_success());
    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn an_undeclared_agent_takes_the_run_scope_of_a_direct_run(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let ws = format!(
        "http://localhost:{}/api/w/test-workspace",
        server.addr.port()
    );
    sqlx::raw_sql(
        r#"INSERT INTO resource (workspace_id, path, value, resource_type, extra_perms, created_by)
            VALUES ('test-workspace', 'u/test-user/declared_agent', '{"tools": []}', 'ai_agent', '{}', 'test-user'),
                   ('test-workspace', 'u/test-user/other_agent', '{"tools": []}', 'ai_agent', '{}', 'test-user');
         INSERT INTO app (id, workspace_id, path, summary, policy, versions)
            VALUES (990021, 'test-workspace', 'u/test-user/vapp3', '',
                    '{"execution_mode": "viewer", "triggerables_v2":
                      {"a:agent/u/test-user/declared_agent": {"static_inputs": {}, "one_of_inputs": {}}}}'::jsonb,
                    '{990022}');
         INSERT INTO app_version (id, app_id, value, created_by)
            VALUES (990022, 990021, '{}', 'test-user');
         INSERT INTO token(token_hash, token_prefix, token, email, label, super_admin, scopes)
            VALUES (encode(sha256('EMBED_APP_TOKEN'::bytea), 'hex'), 'EMBED_APP_', 'EMBED_APP_TOKEN',
                    'test@windmill.dev', 'app embed token', false,
                    ARRAY['apps:run', 'app_embed', 'jobs:run:agents:u/test-user/other_agent']);"#,
    )
    .execute(&db)
    .await?;

    let client = reqwest::Client::new();
    let mint = |scopes: serde_json::Value| {
        let (ws, client) = (ws.clone(), client.clone());
        async move {
            client
                .post(ws.replace("/w/test-workspace", "/users/tokens/create"))
                .bearer_auth("SECRET_TOKEN")
                .json(&json!({ "label": "scoped", "scopes": scopes }))
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap()
        }
    };
    // An agent has no deployer to exempt it, so its viewer approves the app first, as they
    // would from a signed-in session (an API token cannot). The agent's version is its value's
    // digest, which the review does not show.
    let review: serde_json::Value = client
        .get(format!("{ws}/apps/run_approval/p/u/test-user/vapp3"))
        .bearer_auth("SECRET_TOKEN")
        .send()
        .await?
        .json()
        .await?;
    sqlx::query(
        r#"INSERT INTO dynamic_select_approval
             (workspace_id, email, runnable_kind, runnable_path, version, settings_digest,
              runnable_versions)
           VALUES ('test-workspace', 'test@windmill.dev', 'app', 'u/test-user/vapp3', $1,
                   $2::bigint, jsonb_build_object('agent/u/test-user/declared_agent',
                     ('x' || left(encode(sha256('{"tools":[]}'::bytea), 'hex'), 16))::bit(64)::bigint))"#,
    )
    .bind(review["version"].as_i64())
    .bind(review["settings_digest"].as_str())
    .execute(&db)
    .await?;
    let app_only = mint(json!(["apps:run:u/test-user/vapp3"])).await;
    let with_run = mint(json!([
        "apps:run:u/test-user/vapp3",
        "jobs:run:agents:u/test-user/other_agent"
    ]))
    .await;
    let run = |token: String, path: &'static str| {
        let (ws, client) = (ws.clone(), client.clone());
        async move {
            let resp = client
                .post(format!("{ws}/apps_u/execute_component/u/test-user/vapp3"))
                .bearer_auth(token)
                .json(&json!({ "component": "a", "path": path,
                               "args": { "user_message": "hi" } }))
                .send()
                .await
                .unwrap();
            (resp.status(), resp.text().await.unwrap())
        }
    };
    let (status, body) = run(app_only.clone(), "agent/u/test-user/declared_agent").await;
    assert!(status.is_success(), "declared: {status} {body}");
    let (status, body) = run(app_only, "agent/u/test-user/other_agent").await;
    assert_eq!(status, 403, "undeclared, apps:run only: {body}");
    let (status, body) = run(with_run, "agent/u/test-user/other_agent").await;
    assert!(
        status.is_success(),
        "undeclared, with jobs:run: {status} {body}"
    );
    // An embed token stands for the app's own code: a run scope on it does not widen the app.
    let (status, body) = run(
        "EMBED_APP_TOKEN".to_string(),
        "agent/u/test-user/other_agent",
    )
    .await;
    assert!(
        status == 401 && body.contains("not declared by this app"),
        "embed token: {status} {body}"
    );
    Ok(())
}
