//! Approving an MCP client takes the user's own credential, and grants MCP scopes only.
#![cfg(feature = "mcp")]

use serde_json::json;
use sqlx::{Pool, Postgres};
use windmill_common::{auth::create_jwt_token, db::Authed};
use windmill_test_utils::*;

const REDIRECT: &str = "http://localhost:9/cb";

#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_mcp_client_approval_needs_own_credential_and_mcp_scopes(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    set_jwt_secret().await;
    let server = ApiServer::start_mcp(db.clone()).await?;
    let base = format!("http://localhost:{}/api", server.addr.port());
    let http = reqwest::Client::new();

    let client_id = http
        .post(format!("{base}/mcp/oauth/server/register"))
        .json(&json!({ "client_name": "test", "redirect_uris": [REDIRECT] }))
        .send()
        .await?
        .json::<serde_json::Value>()
        .await?["client_id"]
        .as_str()
        .unwrap()
        .to_string();
    let approve = |path: &'static str, bearer: String, scope: &'static str| {
        http.post(format!("{base}{path}"))
            .bearer_auth(bearer)
            .json(&json!({
                "client_id": client_id, "redirect_uri": REDIRECT, "scope": scope, "state": "",
                "code_challenge": "q9x8Sam6B6iSaQRwyLQdPrK3Ob2wfH1sNsUhYehHwh8",
                "code_challenge_method": "S256", "workspace_id": "test-workspace",
            }))
            .send()
    };
    let workspaced = "/w/test-workspace/mcp/oauth/server/approve";
    let gateway = "/mcp/gateway/oauth/server/approve";

    // A job running as an ordinary member of the workspace.
    let job_token = create_jwt_token(
        Authed {
            email: "test2@windmill.dev".to_string(),
            username: "test-user-2".to_string(),
            is_admin: false,
            is_operator: false,
            groups: vec![],
            folders: vec![],
            scopes: None,
            token_prefix: None,
            mcp_client: None,
            capabilities: None,
            extra_scopes: None,
        },
        "test-workspace",
        3600,
        Some(queued_job_id(&db).await),
        None,
        None,
        None,
    )
    .await?;
    let resp = approve(workspaced, job_token, "mcp:all").await?;
    let status = resp.status();
    let body = resp.text().await?;
    assert_eq!(status, 401, "{body}");
    assert!(body.contains("cannot approve an MCP client"), "{body}");

    // The same member's own token approves MCP scopes, and nothing else.
    let own = "SECRET_TOKEN_2".to_string();
    for path in [workspaced, gateway] {
        assert_eq!(
            approve(path, own.clone(), "mcp:all").await?.status(),
            200,
            "{path}"
        );
        for scope in ["", "jobs:read"] {
            assert_eq!(
                approve(path, own.clone(), scope).await?.status(),
                400,
                "{path} {scope:?}"
            );
        }
    }
    Ok(())
}
