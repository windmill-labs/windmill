//! A Viewer app runs a script or flow its policy does not declare only if the caller can read it,
//! as `/jobs/run/p` does.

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
