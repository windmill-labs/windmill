//! Regression test for the MCP token-exfiltration vulnerability.
//!
//! `POST /api/w/{w}/resources/mcp_tools/{path}` builds an MCP client from a
//! resource whose `token` field is a `$var:` reference. Before the fix the token
//! was resolved with `get_secret_value_as_admin` on the bare DB pool — no RLS,
//! no audit — so any workspace member who could read an MCP *resource* could
//! point its token at *any* secret variable in the workspace (e.g. one in an
//! admin-only folder) and have it decrypted and shipped as a bearer token.
//!
//! The fix resolves the token through the caller's permissioned path
//! (`get_value_internal` over the authed `user_db`), so the variable RLS — the
//! same gate as `variables/get_value` — applies and the secret read is audited.
//!
//! This test pins, against the `mcp_token_exfil` fixture:
//!   - a plain developer (test-user-3) who can read the MCP resource but has no
//!     access to the locked secret is DENIED (401) at token resolution, before
//!     any connection is attempted, and the secret never leaks;
//!   - an admin (test-user) who can read the secret is still refused while the
//!     resource's last editor (the developer) cannot read it, since that editor
//!     picks the URL the admin's secret would be sent to;
//!   - once the admin is the last editor, the token resolves and the request
//!     only fails later at the connect/SSRF step — proving the legitimate path
//!     still resolves the token (no over-blocking).
//!
//! `POST .../resources/mcp_call_tool/{path}` reaches the same MCP server through
//! the same resource, so it is pinned to the same property here — both handlers
//! share `connect_mcp_client`, and a future split of that helper must not let
//! one of them regress.
//!
//! SSRF rejection of an author-controlled URL is covered by the unit test in
//! `windmill-mcp` (`from_resource_rejects_ssrf_url`).
#![cfg(feature = "mcp")]

use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

const SECRET_VALUE: &str = "S3CRET-MCP-TOKEN-VALUE";
const RESOURCE_PATH: &str = "u/test-user-3/evil_mcp";

fn client() -> reqwest::Client {
    reqwest::Client::new()
}

async fn list_tools(base: &str, path: &str, token: &str) -> (reqwest::StatusCode, String) {
    let resp = client()
        .post(format!("{base}/{path}"))
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .await
        .expect("request");
    let status = resp.status();
    let body = resp.text().await.expect("body");
    (status, body)
}

async fn post(
    base: &str,
    path: &str,
    token: &str,
    body: serde_json::Value,
) -> (reqwest::StatusCode, String) {
    let resp = client()
        .post(format!("{base}/{path}"))
        .header("Authorization", format!("Bearer {token}"))
        .json(&body)
        .send()
        .await
        .expect("request");
    let status = resp.status();
    let body = resp.text().await.expect("body");
    (status, body)
}

/// Insert the locked secret variable with a real, workspace-key-encrypted value
/// so an authorized read genuinely decrypts it.
async fn insert_locked_secret(db: &Pool<Postgres>) -> anyhow::Result<()> {
    let mc = windmill_common::variables::build_crypt(db, "test-workspace").await?;
    let encrypted = windmill_common::variables::encrypt(&mc, SECRET_VALUE);
    // Runtime-checked query (not the `query!` macro) so no offline `.sqlx` cache
    // entry is needed for this test-only insert.
    sqlx::query(
        "INSERT INTO variable (workspace_id, path, value, is_secret, description, extra_perms)
         VALUES ('test-workspace', 'f/locked/secret_token', $1, true, 'Locked secret', '{}')",
    )
    .bind(&encrypted)
    .execute(db)
    .await?;
    Ok(())
}

fn assert_editor_refusal(status: reqwest::StatusCode, body: &str) {
    assert_eq!(
        status,
        reqwest::StatusCode::BAD_REQUEST,
        "admin must be refused while the last editor cannot read the secret (got {status}): {body}"
    );
    assert!(
        body.contains("its last editor cannot read"),
        "refusal should come from the last-editor check: {body}"
    );
    assert!(
        !body.contains(SECRET_VALUE),
        "the secret must never leak: {body}"
    );
}

async fn make_admin_last_editor(db: &Pool<Postgres>) -> anyhow::Result<()> {
    sqlx::query(
        "UPDATE resource
         SET created_by = 'test-user', value = value || '{\"name\": \"resaved\"}'::jsonb
         WHERE workspace_id = 'test-workspace' AND path = $1",
    )
    .bind(RESOURCE_PATH)
    .execute(db)
    .await?;
    Ok(())
}

#[sqlx::test(fixtures("base", "mcp_token_exfil"))]
async fn test_mcp_token_not_exfiltrated(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;

    insert_locked_secret(&db).await?;

    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let base = format!("http://localhost:{port}/api/w/test-workspace/resources/mcp_tools");
    let path = RESOURCE_PATH;

    // ---- CORE REGRESSION: the developer can read the resource but must NOT be
    //      able to resolve the locked secret. They are denied (401) at the
    //      variable-RLS gate, before any MCP connection is attempted, and the
    //      secret never appears in the response.
    let (status, body) = list_tools(&base, path, "SECRET_TOKEN_3").await;
    assert_eq!(
        status,
        reqwest::StatusCode::UNAUTHORIZED,
        "developer must be denied resolving a secret they can't read (got {status}): {body}"
    );
    assert!(
        !body.contains(SECRET_VALUE),
        "the locked secret must never leak to the developer: {body}"
    );
    assert!(
        body.contains("nothing grants you access"),
        "denial should come from the variable-RLS gate, not a connection error: {body}"
    );
    // Pre-fix, the token was decrypted as admin and the handler proceeded to the
    // connection step; that path must no longer be reached for the developer.
    assert!(
        !body.contains("Failed to connect to MCP server"),
        "developer must be blocked before the connection step (would mean the token was resolved): {body}"
    );

    let (status, body) = list_tools(&base, path, "SECRET_TOKEN").await;
    assert_editor_refusal(status, &body);

    // ---- NO OVER-BLOCKING: with the admin as last editor the token resolves and
    //      the request only fails later at the connect/SSRF step.
    make_admin_last_editor(&db).await?;
    let (status, body) = list_tools(&base, path, "SECRET_TOKEN").await;
    assert_ne!(
        status,
        reqwest::StatusCode::UNAUTHORIZED,
        "admin must clear the variable-RLS gate (got {status}): {body}"
    );
    assert!(
        body.contains("Failed to connect to MCP server"),
        "admin should resolve the token and only fail at the connect/SSRF step: {body}"
    );

    Ok(())
}

#[sqlx::test(fixtures("base", "mcp_token_exfil"))]
async fn test_mcp_call_tool_token_not_exfiltrated(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;

    insert_locked_secret(&db).await?;

    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let base = format!("http://localhost:{port}/api/w/test-workspace/resources/mcp_call_tool");
    let body = serde_json::json!({ "tool": "whoami", "arguments": {} });

    let (status, resp) = post(&base, RESOURCE_PATH, "SECRET_TOKEN_3", body.clone()).await;
    assert_eq!(
        status,
        reqwest::StatusCode::UNAUTHORIZED,
        "developer must be denied resolving a secret they can't read (got {status}): {resp}"
    );
    assert!(
        !resp.contains(SECRET_VALUE),
        "the locked secret must never leak to the developer: {resp}"
    );
    assert!(
        resp.contains("nothing grants you access"),
        "denial should come from the variable-RLS gate, not a connection error: {resp}"
    );
    assert!(
        !resp.contains("Failed to connect to MCP server"),
        "developer must be blocked before the connection step (would mean the token was resolved): {resp}"
    );

    let (status, resp) = post(&base, RESOURCE_PATH, "SECRET_TOKEN", body.clone()).await;
    assert_editor_refusal(status, &resp);

    make_admin_last_editor(&db).await?;
    let (status, resp) = post(&base, RESOURCE_PATH, "SECRET_TOKEN", body).await;
    assert_ne!(
        status,
        reqwest::StatusCode::UNAUTHORIZED,
        "admin must clear the variable-RLS gate (got {status}): {resp}"
    );
    assert!(
        resp.contains("Failed to connect to MCP server"),
        "admin should resolve the token and only fail at the connect/SSRF step: {resp}"
    );

    Ok(())
}

/// A member whose role cannot load secrets, but can read one, must not point a server they edit
/// at it: the token would go to the address they chose.
#[sqlx::test(fixtures("base", "mcp_token_exfil"))]
async fn test_mcp_token_not_sent_for_role_without_code(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;

    insert_locked_secret(&db).await?;
    sqlx::query(
        "UPDATE variable SET extra_perms = '{\"u/test-user-3\": false}'
         WHERE workspace_id = 'test-workspace' AND path = 'f/locked/secret_token'",
    )
    .execute(&db)
    .await?;
    sqlx::query(
        "UPDATE usr SET operator = true WHERE workspace_id = 'test-workspace' AND username = 'test-user-3'",
    )
    .execute(&db)
    .await?;
    // A token of its own: the auth cache is process-wide and keyed by token, and the other tests
    // of this binary resolve SECRET_TOKEN_3 as a developer concurrently.
    sqlx::query(
        "INSERT INTO token(token_hash, token_prefix, token, email, label, super_admin)
         VALUES (encode(sha256('OPERATOR_TOKEN_3'::bytea), 'hex'), 'OPERATOR_T', 'OPERATOR_TOKEN_3',
                 'test3@windmill.dev', 'operator token 3', false)",
    )
    .execute(&db)
    .await?;

    let server = ApiServer::start(db.clone()).await?;
    let base = format!(
        "http://localhost:{}/api/w/test-workspace/resources/mcp_tools",
        server.addr.port()
    );
    let (status, body) = list_tools(&base, RESOURCE_PATH, "OPERATOR_TOKEN_3").await;
    assert_eq!(status, reqwest::StatusCode::FORBIDDEN, "{body}");
    assert!(body.contains("cannot load secret values"), "{body}");
    assert!(!body.contains(SECRET_VALUE), "{body}");
    Ok(())
}
